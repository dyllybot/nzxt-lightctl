use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use crate::mapping;
use crate::protocol::{self, ActiveEffect, Color, ColorPackets, LedMask, ProfileLighting};
use crate::variants::{self, Variant};

const PACKET_DELAY: Duration = Duration::from_millis(1);
const INIT_DELAY: Duration = Duration::from_millis(10);
const SETTING_TIMEOUT: Duration = Duration::from_secs(1);

pub enum ProfileBackground<'a> {
    Solid(Color),
    Zones { colors: &'a [(usize, Color)], replace: bool },
}

pub enum ProfileEffectCommand {
    Read,
    Disable,
    Set(ActiveEffect),
}

pub struct Device {
    path: PathBuf,
    pub variant: &'static Variant,
}

pub struct OpenDevice {
    file: fs::File,
    pub variant: &'static Variant,
}

impl Device {
    /// Scan sysfs to find an NZXT Function keyboard on hidraw interface 1.
    pub fn detect() -> io::Result<Self> {
        let hidraw_dir = PathBuf::from("/sys/class/hidraw");
        let entries = fs::read_dir(&hidraw_dir).map_err(|e| {
            io::Error::new(e.kind(), format!("Cannot read /sys/class/hidraw: {e}"))
        })?;

        for entry in entries {
            let entry = entry?;
            let uevent_path = entry.path().join("device/uevent");
            let uevent = match fs::read_to_string(&uevent_path) {
                Ok(s) => s,
                Err(_) => continue,
            };

            // Must be on input1 (the LED control interface)
            if !uevent.contains("input1") {
                continue;
            }

            // Check for NZXT VID
            if !uevent.contains(&format!("{:04X}", variants::VID))
                && !uevent.contains(&format!("{:04x}", variants::VID))
            {
                continue;
            }

            // Try to match a known PID
            for variant in variants::VARIANTS {
                let pid_upper = format!("{:04X}", variant.pid);
                let pid_lower = format!("{:04x}", variant.pid);
                if uevent.contains(&pid_upper) || uevent.contains(&pid_lower) {
                    let dev_path =
                        PathBuf::from("/dev").join(entry.file_name());
                    return Ok(Device {
                        path: dev_path,
                        variant,
                    });
                }
            }
        }

        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No NZXT Function keyboard found. Is it plugged in?",
        ))
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub fn open(&self) -> io::Result<OpenDevice> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.path)
            .map_err(|e| {
                if e.kind() == io::ErrorKind::PermissionDenied {
                    io::Error::new(
                        e.kind(),
                        format!(
                            "Permission denied on {}. Install the 70-nzxt-lightctl.rules \
                             udev rule (see README), then reconnect the keyboard.",
                            self.path.display()
                        ),
                    )
                } else {
                    e
                }
            })?;

        Ok(OpenDevice {
            file,
            variant: self.variant,
        })
    }
}

impl OpenDevice {
    fn write_packet(&mut self, pkt: &[u8]) -> io::Result<()> {
        self.file.write_all(pkt)?;
        thread::sleep(PACKET_DELAY);
        Ok(())
    }

    pub fn send_colors(&mut self, colors: &[Color; 10], brightness: Option<u8>) -> io::Result<()> {
        let mut packets = protocol::build_color_packets(colors, self.variant);
        let mut off = Vec::new();
        for assignment in mapping::load(self.variant)?.keys.values() {
            if assignment.off {
                off.push(assignment.led);
            } else if let Some(zone) = &assignment.zone {
                let user_zone = self
                    .variant
                    .zone_name_to_user_index(zone)
                    .expect("mapping load validated the zone");
                let slot = self.variant.user_to_internal()[user_zone];
                protocol::move_led(&mut packets, assignment.led, slot);
            }
        }

        if !off.is_empty() {
            if let Some(slot) = colors.iter().position(|&color| color == (0, 0, 0)) {
                for led in off {
                    protocol::move_led(&mut packets, led, slot);
                }
            } else {
                protocol::append_black_zone(&mut packets, &off);
            }
        }
        self.send_packets(&packets, brightness)
    }

    pub fn set_brightness(&mut self, level: u8) -> io::Result<()> {
        self.check_brightness_support()?;
        self.lock_output()?;
        self.write_brightness(level)
    }

    pub fn brightness(&mut self) -> io::Result<u8> {
        self.check_brightness_support()?;
        self.lock_output()?;
        self.query_brightness()
    }

    pub fn profile(&mut self) -> io::Result<u8> {
        self.check_minitkl_support("Profile selection")?;
        self.lock_output()?;
        self.query_profile()
    }

    pub fn select_profile(&mut self, number: u8) -> io::Result<u8> {
        self.check_minitkl_support("Profile selection")?;
        self.lock_output()?;
        self.exchange_setting(&protocol::build_profile_packet(number - 1), "the profile")?;
        let active = self.query_profile()?;
        if active != number {
            return Err(io::Error::other(format!(
                "The keyboard reports profile {active} after selecting profile {number}"
            )));
        }
        Ok(active)
    }

    pub fn set_profile_effect_color(&mut self, color: Color) -> io::Result<u8> {
        self.check_minitkl_support("Onboard effect colors")?;
        self.lock_output()?;
        let active = self.query_profile()?;
        let index = active - 1;
        let effect = self.read_profile_effect(index)?;
        let edited = protocol::profile_effect_with_color(effect, color).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                format!("Le profil {active} doit utiliser un effet Fondu ou Ligne compatible."),
            )
        })?;
        self.update_profile_effect(index, effect, edited)?;
        Ok(active)
    }

    pub fn profile_effect(
        &mut self,
        expected_profile: u8,
        command: ProfileEffectCommand,
    ) -> io::Result<[u8; protocol::PACKET_SIZE]> {
        if self.variant.pid != 0x2108 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Les effets de profil sont disponibles sur le Function MiniTKL ISO.",
            ));
        }
        self.lock_output()?;
        let active = self.require_active_profile(Some(expected_profile))?;
        let index = active - 1;
        let current = self.read_profile_effect(index)?;
        let edited = match command {
            ProfileEffectCommand::Read => return Ok(current),
            ProfileEffectCommand::Disable => protocol::empty_profile_effect(index),
            ProfileEffectCommand::Set(effect) => {
                protocol::build_profile_effect(index, current, effect)
            }
        };
        self.update_profile_effect(index, current, edited)?;
        Ok(edited)
    }

    fn update_profile_effect(
        &mut self,
        index: u8,
        current: [u8; protocol::PACKET_SIZE],
        edited: [u8; protocol::PACKET_SIZE],
    ) -> io::Result<()> {
        if current == edited {
            return Ok(());
        }
        let base = self.read_profile_base(index)?;
        let request = if edited == protocol::empty_profile_effect(index) {
            protocol::clear_profile_effect(index)
        } else {
            ProfileLighting::Effect.write(edited)
        };
        self.exchange_report(&request, "the profile effect", |packet| {
            protocol::is_profile_lighting_reply(packet, index).then_some(())
        })?;

        // CAM reapplies the existing base record after changing the effect.
        self.write_profile_base(&base)?;
        if self.read_profile_effect(index)? != edited {
            let active = index + 1;
            return Err(io::Error::other(format!(
                "Le clavier n’a pas confirmé l’effet sur le profil {active}."
            )));
        }
        Ok(())
    }

    pub fn set_profile_background(
        &mut self,
        expected_profile: Option<u8>,
        background: ProfileBackground,
    ) -> io::Result<u8> {
        if self.variant.pid != 0x2108 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "La couleur de fond des profils est disponible sur le Function MiniTKL ISO.",
            ));
        }
        let (masks, off) = self.profile_zone_masks()?;
        self.lock_output()?;
        let active = self.require_active_profile(expected_profile)?;
        let index = active - 1;
        let base = self.read_profile_base(index)?;
        let mut edited = match background {
            ProfileBackground::Solid(color) => {
                let record = protocol::uniform_profile_background(index, color);
                if off == LedMask::default() {
                    record
                } else {
                    protocol::profile_background_with_zone_color(&record, off, (0, 0, 0))
                        .expect("the uniform background and off mask are valid")
                }
            }
            ProfileBackground::Zones { replace: true, .. } => {
                protocol::uniform_profile_background(index, (0, 0, 0))
            }
            ProfileBackground::Zones { replace: false, .. } => base.clone(),
        };
        if let ProfileBackground::Zones { colors, .. } = background {
            for &(zone, color) in colors {
                if masks[zone] == LedMask::default() {
                    continue;
                }
                edited = protocol::profile_background_with_zone_color(&edited, masks[zone], color)
                    .ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::Unsupported,
                            format!(
                                "Pour modifier des zones, appliquez d’abord une couleur unie \
                                 sur le profil {active}."
                            ),
                        )
                    })?;
            }
        }
        if edited != base {
            self.write_profile_base(&edited)?;
            if self.read_profile_base(index)? != edited {
                return Err(io::Error::other(format!(
                    "Le clavier n’a pas confirmé le fond du profil {active}."
                )));
            }
        }
        Ok(active)
    }

    fn profile_zone_masks(&self) -> io::Result<(Vec<LedMask>, LedMask)> {
        let mapping = mapping::load(self.variant)?;
        let mut zones = protocol::default_led_zones(self.variant);
        let mut off = LedMask::default();
        for assignment in mapping.keys.values() {
            let led = usize::from(assignment.led);
            if assignment.off {
                zones[led] = "";
                off[led / 8] |= (1 << (led % 8)) & protocol::MINITKL_ISO_LEDS[led / 8];
            } else if let Some(name) = assignment.zone.as_deref() {
                zones[led] = name;
            }
        }
        let mut masks = vec![LedMask::default(); self.variant.zone_count];
        for (led, zone) in zones.into_iter().enumerate() {
            if let Some(index) = self.variant.zone_name_to_user_index(zone) {
                masks[index][led / 8] |= (1 << (led % 8)) & protocol::MINITKL_ISO_LEDS[led / 8];
            }
        }
        Ok((masks, off))
    }

    fn read_profile_base(&mut self, index: u8) -> io::Result<Vec<u8>> {
        let setting = "the profile background";
        let request = ProfileLighting::Base.query(index);
        self.write_packet(&request)?;
        let deadline = Instant::now() + SETTING_TIMEOUT;
        self.wait_for_echo(&request, setting, deadline)?;
        let (remaining, mut record) = self.wait_for_report(setting, deadline, |packet| {
            let data = protocol::profile_fragment(packet, packet[2], true)?;
            data.starts_with(&[1, index]).then(|| (packet[2], data.to_vec()))
        })?;
        for remaining in (0..remaining).rev() {
            self.wait_for_report(setting, deadline, |packet| {
                let data = protocol::profile_fragment(packet, remaining, false)?;
                record.extend_from_slice(data);
                Some(())
            })?;
        }
        Ok(record)
    }

    fn write_profile_base(&mut self, record: &[u8]) -> io::Result<()> {
        let packets = protocol::build_profile_base_packets(record).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Invalid profile background record")
        })?;
        let setting = "the profile background";
        for packet in &packets {
            self.write_packet(packet)?;
        }
        let deadline = Instant::now() + SETTING_TIMEOUT;
        for packet in &packets {
            self.wait_for_echo(packet, setting, deadline)?;
        }
        self.wait_for_report(setting, deadline, |packet| {
            protocol::is_profile_lighting_reply(packet, record[1]).then_some(())
        })
    }

    fn read_profile_effect(&mut self, index: u8) -> io::Result<[u8; protocol::PACKET_SIZE]> {
        let query = ProfileLighting::Effect.query(index);
        self.exchange_report(&query, "the profile effect", |packet| {
            (protocol::is_profile_lighting_reply(packet, index)
                || *packet == protocol::empty_profile_effect(index))
                .then_some(*packet)
        })
    }

    fn require_active_profile(&mut self, expected: Option<u8>) -> io::Result<u8> {
        let active = self.query_profile()?;
        if let Some(expected) = expected
            && expected != active
        {
            return Err(io::Error::other(format!(
                "Le profil actif est passé de {expected} à {active}. Actualisez la détection."
            )));
        }
        Ok(active)
    }

    fn query_profile(&mut self) -> io::Result<u8> {
        self.exchange_setting(&protocol::build_profile_query(), "the profile")
            .map(|index| index + 1)
    }

    fn write_brightness(&mut self, level: u8) -> io::Result<()> {
        // The keyboard must finish notifying the change before it can process the readback.
        self.exchange_setting(&protocol::build_brightness_packet(level), "its brightness")?;
        let actual = self.query_brightness()?;
        if actual != level {
            return Err(io::Error::other(format!(
                "The keyboard reports {actual}% brightness after setting {level}%"
            )));
        }
        Ok(())
    }

    fn query_brightness(&mut self) -> io::Result<u8> {
        self.exchange_setting(&protocol::build_brightness_query(), "its brightness")
    }

    fn exchange_setting(
        &mut self,
        request: &[u8; protocol::PACKET_SIZE],
        setting: &str,
    ) -> io::Result<u8> {
        self.exchange_report(request, setting, |packet| {
            protocol::setting_value_from_reply(request[3], packet)
        })
    }

    fn exchange_report<T>(
        &mut self,
        request: &[u8; protocol::PACKET_SIZE],
        setting: &str,
        decode: impl Fn(&[u8; protocol::PACKET_SIZE]) -> Option<T>,
    ) -> io::Result<T> {
        self.write_packet(request)?;
        let deadline = Instant::now() + SETTING_TIMEOUT;
        self.wait_for_echo(request, setting, deadline)?;
        self.wait_for_report(setting, deadline, decode)
    }

    fn wait_for_echo(
        &mut self,
        request: &[u8; protocol::PACKET_SIZE],
        setting: &str,
        deadline: Instant,
    ) -> io::Result<()> {
        self.wait_for_report(setting, deadline, |packet| {
            (packet[..3] == [request[0], 0xe5, request[2]] && packet[3..] == request[3..])
                .then_some(())
        })
    }

    fn wait_for_report<T>(
        &mut self,
        setting: &str,
        deadline: Instant,
        mut decode: impl FnMut(&[u8; protocol::PACKET_SIZE]) -> Option<T>,
    ) -> io::Result<T> {
        loop {
            let mut packet = [0; protocol::PACKET_SIZE];
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("The keyboard did not confirm {setting}"),
                ));
            }
            let mut fd = libc::pollfd {
                fd: self.file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // Each hidraw read returns a single report from this descriptor's own queue.
            let ready = unsafe { libc::poll(&mut fd, 1, remaining.as_millis().max(1) as i32) };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if ready == 0 {
                continue;
            }
            let count = self.file.read(&mut packet)?;
            if count == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Keyboard disconnected"));
            }
            if count != packet.len() {
                continue;
            }
            if let Some(value) = decode(&packet) {
                return Ok(value);
            }
        }
    }

    pub fn test_led(&mut self, led: u8, color: Color) -> io::Result<()> {
        let packets = protocol::build_led_test_packets(led, color, self.variant);
        self.send_packets(&packets, None)
    }

    fn check_brightness_support(&self) -> io::Result<()> {
        self.check_minitkl_support("Brightness control")
    }

    fn check_minitkl_support(&self, feature: &str) -> io::Result<()> {
        if self.variant.is_function_minitkl() {
            return Ok(());
        }
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("{feature} is available on the original NZXT Function MiniTKL"),
        ))
    }

    fn lock_output(&self) -> io::Result<()> {
        if unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn send_packets(&mut self, packets: &ColorPackets, brightness: Option<u8>) -> io::Result<()> {
        if brightness.is_some() {
            self.check_brightness_support()?;
        }
        // Keep the initialization, color and brightness reports together.
        self.lock_output()?;
        let init_pkts = protocol::build_init_packets();
        for pkt in &init_pkts {
            self.write_packet(pkt)?;
        }
        thread::sleep(INIT_DELAY);

        for pkt in packets {
            self.write_packet(pkt)?;
        }
        if let Some(level) = brightness {
            self.write_brightness(level)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixDatagram;

    #[test]
    fn changes_the_effect_in_the_profile_read_from_the_keyboard() {
        let padded = |prefix: &[u8]| {
            let mut packet = [0; protocol::PACKET_SIZE];
            packet[..prefix.len()].copy_from_slice(prefix);
            packet
        };
        let profile_query = padded(&[0x43, 0x81, 0x00, 0x44]);
        let active_four = padded(&[0x43, 0x81, 0x00, 0x03]);
        let effect_query = padded(&[0x43, 0x82, 0x00, 0x38, 0x03]);
        let base_query = padded(&[0x43, 0x82, 0x00, 0x31, 0x03]);
        let base = padded(&[0x43, 0xAF, 0x00, 0x01, 0x03, 0x05, 0xAA]);
        let mut effect = padded(&[0x43, 0x9C, 0x00, 0x01, 0x03, 0x09]);
        effect[27..31].copy_from_slice(&[0x02, 0x13, 0x14, 0x15]);
        let mut edited = effect;
        edited[28..31].copy_from_slice(&[0x10, 0x83, 0xF5]);
        let mut effect_write = edited;
        effect_write[3] = 0x37;
        let mut base_write = base;
        base_write[3] = 0x30;

        let (local, remote) = UnixDatagram::pair().unwrap();
        remote.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let responder = thread::spawn(move || {
            for (expected, reply) in [
                (profile_query, active_four),
                (effect_query, effect),
                (base_query, base),
                (effect_write, edited),
                (base_write, base),
                (effect_query, edited),
            ] {
                let mut packet = [0; protocol::PACKET_SIZE];
                assert_eq!(remote.recv(&mut packet).unwrap(), packet.len());
                assert_eq!(packet, expected);
                packet[1] = 0xE5;
                remote.send(&packet).unwrap();
                remote.send(&reply).unwrap();
            }
        });
        let mut device = OpenDevice {
            file: fs::File::from(OwnedFd::from(local)),
            variant: variants::VARIANTS.iter().find(|variant| variant.pid == 0x2108).unwrap(),
        };
        let result = device.set_profile_effect_color((0x10, 0x83, 0xF5));
        responder.join().unwrap();
        assert_eq!(result.unwrap(), 4);
    }
}
