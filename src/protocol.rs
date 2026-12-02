use crate::variants::Variant;

const REPORT_ID: u8 = 0x43;
pub const PACKET_SIZE: usize = 64;
const READ_BRIGHTNESS: u8 = 0x40;
const WRITE_BRIGHTNESS: u8 = 0x41;
const READ_PROFILE: u8 = 0x44;
const WRITE_PROFILE: u8 = 0x45;
const WRITE_PROFILE_BASE: u8 = 0x30;
const CLEAR_PROFILE_EFFECT: u8 = 0x39;
const ZONE_SIZE: usize = 22;
const MASK_SIZE: usize = 16;
const ZONE_COUNT: usize = 10;
const PROFILE_FRAGMENT_SIZE: usize = PACKET_SIZE - 3;
// Union of the LED masks in the MiniTKL ISO's captured static background.
pub const MINITKL_ISO_LEDS: LedMask = [
    0xff, 0xff, 0xff, 0x5f, 0xff, 0xdf, 0xff, 0x7f,
    0xff, 0x6f, 0x27, 0x7e, 0x08, 0x43, 0x08, 0x40,
];

pub type Color = (u8, u8, u8);
pub type LedMask = [u8; MASK_SIZE];
pub type ColorPackets = [[u8; PACKET_SIZE]; 4];
pub const LAST_LED: u8 = (MASK_SIZE * 8 - 1) as u8;
pub const MAX_BRIGHTNESS: u8 = 100;
pub const PROFILE_COUNT: u8 = 4;
pub const MIN_EFFECT_SPEED: u8 = 5;
pub const MAX_EFFECT_SPEED: u8 = 100;

fn new_packet() -> [u8; PACKET_SIZE] {
    let mut pkt = [0u8; PACKET_SIZE];
    pkt[0] = REPORT_ID;
    pkt
}

pub fn build_brightness_packet(level: u8) -> [u8; PACKET_SIZE] {
    build_setting_write(WRITE_BRIGHTNESS, level)
}

pub fn build_brightness_query() -> [u8; PACKET_SIZE] {
    build_setting_query(READ_BRIGHTNESS)
}

pub fn build_profile_packet(index: u8) -> [u8; PACKET_SIZE] {
    build_setting_write(WRITE_PROFILE, index)
}

pub fn build_profile_query() -> [u8; PACKET_SIZE] {
    build_setting_query(READ_PROFILE)
}

#[derive(Clone, Copy)]
pub enum ProfileLighting {
    Base,
    Effect,
}

impl ProfileLighting {
    pub fn query(self, index: u8) -> [u8; PACKET_SIZE] {
        let command = match self {
            Self::Base => 0x31,
            Self::Effect => 0x38,
        };
        build_setting_write(command, index)
    }

    pub fn write(self, mut record: [u8; PACKET_SIZE]) -> [u8; PACKET_SIZE] {
        record[3] = match self {
            Self::Base => WRITE_PROFILE_BASE,
            Self::Effect => 0x37,
        };
        record
    }
}

pub fn build_profile_base_packets(record: &[u8]) -> Option<Vec<[u8; PACKET_SIZE]>> {
    let count = record.len().div_ceil(PROFILE_FRAGMENT_SIZE);
    if record.len() < 2 || count > usize::from(u8::MAX) + 1 {
        return None;
    }

    let packets = record.chunks(PROFILE_FRAGMENT_SIZE).enumerate().map(|(index, bytes)| {
        let mut packet = new_packet();
        packet[1] = bytes.len() as u8;
        packet[2] = (count - index - 1) as u8;
        packet[3..3 + bytes.len()].copy_from_slice(bytes);
        if index == 0 {
            packet[1] |= 0x80;
            packet[3] = WRITE_PROFILE_BASE;
        }
        packet
    });
    Some(packets.collect())
}

pub fn profile_fragment(
    packet: &[u8; PACKET_SIZE],
    remaining: u8,
    first: bool,
) -> Option<&[u8]> {
    let start_flag = if first { 0x80 } else { 0 };
    let length = usize::from(packet[1] & 0x3F);
    (packet[0] == REPORT_ID
        && packet[1] & 0xC0 == start_flag
        && packet[2] == remaining
        && (1..=PROFILE_FRAGMENT_SIZE).contains(&length)
        && (remaining == 0 || length == PROFILE_FRAGMENT_SIZE))
        .then(|| &packet[3..3 + length])
}

pub fn uniform_profile_background(index: u8, color: Color) -> Vec<u8> {
    let mut record = vec![0x01, index];
    append_static_zone(&mut record, MINITKL_ISO_LEDS, color);
    record
}

pub fn profile_background_with_zone_color(
    record: &[u8],
    zone: LedMask,
    color: Color,
) -> Option<Vec<u8>> {
    let (groups, remainder) = record.get(2..)?.as_chunks::<ZONE_SIZE>();
    if groups.is_empty() || !remainder.is_empty() {
        return None;
    }

    let zone = std::array::from_fn(|byte| zone[byte] & MINITKL_ISO_LEDS[byte]);
    if zone == [0; MASK_SIZE] {
        return None;
    }
    let mut remaining_zone = zone;
    let target = [color.0, color.1, color.2];
    let mut updated = record[..2].to_vec();
    for existing in groups {
        if existing[0] != 0x01 || existing[17..19] != [0, 0] {
            return None;
        }
        let mut group = *existing;
        for byte in 0..MASK_SIZE {
            group[byte + 1] &= !zone[byte];
        }
        if group[19..22] == target {
            for byte in 0..MASK_SIZE {
                group[byte + 1] |= remaining_zone[byte];
            }
            remaining_zone.fill(0);
        }
        if group[1..17] != [0; MASK_SIZE] {
            updated.extend_from_slice(&group);
        }
    }
    if remaining_zone != [0; MASK_SIZE] {
        append_static_zone(&mut updated, remaining_zone, color);
    }
    Some(updated)
}

fn append_static_zone(record: &mut Vec<u8>, leds: LedMask, (red, green, blue): Color) {
    record.push(0x01);
    record.extend_from_slice(&leds);
    record.extend_from_slice(&[0x00, 0x00, red, green, blue]);
}

pub fn is_profile_lighting_reply(packet: &[u8; PACKET_SIZE], index: u8) -> bool {
    packet[0] == REPORT_ID
        && packet[1] & 0xC0 == 0x80
        && packet[2..5] == [0x00, 0x01, index]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectKind {
    Fade = 0x08,
    Line = 0x09,
}

impl EffectKind {
    fn color_offset(self) -> usize {
        match self {
            Self::Fade => 27,
            Self::Line => 28,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectColor {
    Rainbow,
    Random,
    Fixed(Color),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveEffect {
    pub kind: EffectKind,
    pub speed: u8,
    pub color: EffectColor,
}

pub fn clear_profile_effect(index: u8) -> [u8; PACKET_SIZE] {
    build_setting_write(CLEAR_PROFILE_EFFECT, index)
}

pub fn empty_profile_effect(index: u8) -> [u8; PACKET_SIZE] {
    build_setting_write(0x02, index)
}

pub fn active_profile_effect(record: &[u8; PACKET_SIZE]) -> Option<ActiveEffect> {
    let kind = match record[5] {
        0x08 => EffectKind::Fade,
        0x09 => EffectKind::Line,
        _ => return None,
    };
    let offset = kind.color_offset();
    let length = usize::from(record[1] & 0x3f);
    if record[1] & 0xc0 != 0x80 || record[25] != 0 {
        return None;
    }
    let color = match record[offset - 1] {
        0x00 if length == offset - 3 => EffectColor::Rainbow,
        0x01 if length == offset - 3 => EffectColor::Random,
        0x02 if length == offset => {
            EffectColor::Fixed((record[offset], record[offset + 1], record[offset + 2]))
        }
        _ => return None,
    };
    if length == offset - 3 && record[offset..].iter().any(|&byte| byte != 0) {
        return None;
    }
    Some(ActiveEffect { kind, speed: record[24], color })
}

pub fn build_profile_effect(
    index: u8,
    previous: [u8; PACKET_SIZE],
    effect: ActiveEffect,
) -> [u8; PACKET_SIZE] {
    let same_kind = active_profile_effect(&previous).is_some_and(|old| old.kind == effect.kind);
    let mut record = if same_kind {
        previous
    } else {
        let mut record = build_setting_write(0x01, index);
        record[5] = effect.kind as u8;
        record[6..22].copy_from_slice(&MINITKL_ISO_LEDS);
        if effect.kind == EffectKind::Line {
            record[26] = 0x03; // Default from CAM when selecting Ligne.
        }
        record
    };
    let offset = effect.kind.color_offset();
    record[24] = effect.speed;
    record[offset..offset + 3].fill(0);
    let (mode, rgb_len) = match effect.color {
        EffectColor::Rainbow => (0x00, 0),
        EffectColor::Random => (0x01, 0),
        EffectColor::Fixed((red, green, blue)) => {
            record[offset..offset + 3].copy_from_slice(&[red, green, blue]);
            (0x02, 3)
        }
    };
    record[offset - 1] = mode;
    record[1] = 0x80 | (offset - 3 + rgb_len) as u8;
    record
}

pub fn profile_effect_with_color(
    record: [u8; PACKET_SIZE],
    color: Color,
) -> Option<[u8; PACKET_SIZE]> {
    let mut effect = active_profile_effect(&record)?;
    effect.color = EffectColor::Fixed(color);
    Some(build_profile_effect(record[4], record, effect))
}

fn build_setting_write(command: u8, value: u8) -> [u8; PACKET_SIZE] {
    let mut packet = new_packet();
    packet[1..5].copy_from_slice(&[0x82, 0x00, command, value]);
    packet
}

fn build_setting_query(command: u8) -> [u8; PACKET_SIZE] {
    let mut packet = new_packet();
    packet[1] = 0x81;
    packet[3] = command;
    packet
}

pub fn setting_value_from_reply(command: u8, packet: &[u8; PACKET_SIZE]) -> Option<u8> {
    // The change notification carries its value one byte later than the query reply.
    let (offset, maximum) = match command {
        READ_BRIGHTNESS => (3, MAX_BRIGHTNESS),
        WRITE_BRIGHTNESS if packet[3] == 0x01 => (4, MAX_BRIGHTNESS),
        READ_PROFILE => (3, PROFILE_COUNT - 1),
        WRITE_PROFILE if packet[3] == 0x01 => (4, PROFILE_COUNT - 1),
        _ => return None,
    };
    let value = packet[offset];
    (packet[..3] == [REPORT_ID, 0x81, 0x00]
        && value <= maximum
        && packet[offset + 1..].iter().all(|&byte| byte == 0))
        .then_some(value)
}

pub fn build_init_packets() -> [[u8; PACKET_SIZE]; 2] {
    let mut pkt1 = new_packet();
    pkt1[1] = 0x81;
    pkt1[3] = 0x84;

    let mut pkt2 = new_packet();
    pkt2[1] = 0x81;
    pkt2[3] = 0x86;

    [pkt1, pkt2]
}

/// Build the 4 color burst packets.
/// `colors` is indexed by internal zone index (10 slots, indices 4/5 null on TKL).
pub fn build_color_packets(colors: &[Color; 10], variant: &Variant) -> ColorPackets {
    [
        build_burst_one(colors, variant),
        build_burst_two(colors),
        build_burst_three(colors, variant),
        build_burst_four(colors),
    ]
}

fn mask_byte(packets: &mut ColorPackets, zone: usize, byte: usize) -> &mut u8 {
    // The mask follows the mode byte. A record can cross a packet boundary.
    let mut offset = zone * ZONE_SIZE + 1 + byte;
    for (packet, header_size) in packets.iter_mut().zip([4, 3, 3, 3]) {
        let payload = &mut packet[header_size..];
        if offset < payload.len() {
            return &mut payload[offset];
        }
        offset -= payload.len();
    }
    unreachable!("zone masks fit in the four color packets")
}

fn led_bit(led: u8) -> (usize, u8) {
    (usize::from(led / 8), 1 << (led % 8))
}

fn remove_led(packets: &mut ColorPackets, led: u8) {
    let (byte, bit) = led_bit(led);
    for zone in 0..ZONE_COUNT {
        *mask_byte(packets, zone, byte) &= !bit;
    }
}

pub fn move_led(packets: &mut ColorPackets, led: u8, destination: usize) {
    remove_led(packets, led);
    let (byte, bit) = led_bit(led);
    *mask_byte(packets, destination, byte) |= bit;
}

pub fn default_led_zones(variant: &Variant) -> Vec<&'static str> {
    let mut packets = build_color_packets(&[(0, 0, 0); ZONE_COUNT], variant);
    let mut names = vec![""; usize::from(LAST_LED) + 1];
    for (slot, &name) in variant.user_to_internal().iter().zip(variant.zone_names) {
        for byte in 0..MASK_SIZE {
            let mask = *mask_byte(&mut packets, *slot, byte);
            for bit in 0..8 {
                if mask & (1 << bit) != 0 {
                    names[byte * 8 + bit] = name;
                }
            }
        }
    }
    names
}

pub fn build_led_test_packets(led: u8, color: Color, variant: &Variant) -> ColorPackets {
    let mut colors = [(0, 0, 0); ZONE_COUNT];
    let test_zone = ZONE_COUNT - 1;
    colors[test_zone] = color;
    let mut packets = build_color_packets(&colors, variant);
    for zone in 0..ZONE_COUNT {
        for byte in 0..MASK_SIZE {
            *mask_byte(&mut packets, zone, byte) = if zone == 0 { 0xFF } else { 0 };
        }
    }
    move_led(&mut packets, led, test_zone);
    packets
}

pub fn append_black_zone(packets: &mut ColorPackets, leds: &[u8]) {
    // The final report has room for one more 22-byte color record.
    let tail = &mut packets[3];
    let payload_length = usize::from(tail[1]);
    let mode_offset = 3 + payload_length;
    tail[1] += ZONE_SIZE as u8;
    tail[mode_offset] = 0x01;
    for &led in leds {
        move_led(packets, led, ZONE_COUNT);
    }
}

/// Burst 1: zones 0-1 (esc-row, number-row)
fn build_burst_one(colors: &[Color; 10], variant: &Variant) -> [u8; PACKET_SIZE] {
    let mut pkt = new_packet();
    pkt[0x01] = 0xBD;
    pkt[0x02] = 0x03;
    pkt[0x03] = 0x10;
    pkt[0x04] = 0x01;
    pkt[0x05] = 0x01;
    pkt[0x07] = 0x03;
    pkt[0x09] = 0x03;
    pkt[0x0B] = 0x03;
    pkt[0x0D] = variant.mapping_byte;
    pkt[0x0F] = 0x03;
    pkt[0x1A] = 0x01;
    pkt[0x1B] = 0x06;
    pkt[29] = 0x0C;
    pkt[31] = 0x0C;
    pkt[33] = 0x0C;
    pkt[35] = 0x0C;
    pkt[37] = 0x04;
    pkt[48] = 0x01;
    pkt[49] = 0x60;
    pkt[51] = 0xC0;
    pkt[53] = 0xC0;
    pkt[55] = 0xC0;
    pkt[57] = 0xC0;
    pkt[59] = 0x20;

    for zone_idx in 0..2 {
        let (r, g, b) = colors[zone_idx];
        pkt[(zone_idx * 22) + 23] = r;
        pkt[(zone_idx * 22) + 24] = g;
        pkt[(zone_idx * 22) + 25] = b;
    }

    pkt
}

/// Burst 2: zones 2-4 (caps-row, shift-row, null/numpad-upper)
fn build_burst_two(colors: &[Color; 10]) -> [u8; PACKET_SIZE] {
    let mut pkt = new_packet();
    pkt[0x01] = 0x3D;
    pkt[0x02] = 0x02;
    pkt[0x09] = 0x01;
    pkt[0x0A] = 0x80;
    pkt[0x0B] = 0x01;
    pkt[0x0D] = 0x03;
    pkt[0x0F] = 0x03;
    pkt[0x11] = 0x03;
    pkt[0x13] = 0x03;
    pkt[0x1F] = 0x01;
    pkt[0x2C] = 0xC0;
    pkt[0x2E] = 0x46;
    pkt[0x2F] = 0x0E;
    pkt[0x35] = 0x01;

    for zone_idx in 0..3 {
        let offset = zone_idx + 2;
        let (r, g, b) = colors[offset];
        pkt[(zone_idx * 22) + 6] = r;
        pkt[(zone_idx * 22) + 7] = g;
        pkt[(zone_idx * 22) + 8] = b;
    }

    pkt
}

/// Burst 3: zones 5-7 (null/numpad-lower, arrows, nav-cluster)
fn build_burst_three(colors: &[Color; 10], variant: &Variant) -> [u8; PACKET_SIZE] {
    let mut pkt = new_packet();
    pkt[0x01] = 0x3D;
    pkt[0x02] = 0x01;
    pkt[0x05] = 0x32;
    pkt[0x06] = 0x04;
    pkt[0x07] = 0xB0;
    pkt[0x08] = 0x11;
    pkt[0x0E] = 0x01;
    pkt[0x10] = 0x40;
    pkt[0x18] = 0x40;
    pkt[0x1A] = 0x40;
    pkt[0x1B] = 0x08;
    pkt[0x1C] = 0x43;
    pkt[0x1D] = 0x08;
    pkt[0x1E] = 0x40;
    pkt[0x24] = 0x01;
    pkt[0x26] = 0x30;
    pkt[0x28] = 0x40;
    pkt[0x2A] = 0x60;
    pkt[0x2C] = 0x60;
    pkt[0x2E] = 0x20;
    pkt[0x30] = 0x34;
    pkt[58] = 0x01;
    pkt[60] = 0x0E;
    pkt[62] = 0x1C;

    // On the MiniTKL, Scroll Lock belongs to navigation and the left arrow
    // (LED 93) belongs to the arrow cluster.
    if variant.is_function_minitkl() {
        const LEFT_ARROW_BIT: u8 = 0x20;
        const SCROLL_LOCK_BIT: u8 = 0x40;
        pkt[0x10] &= !SCROLL_LOCK_BIT;
        pkt[0x1A] |= LEFT_ARROW_BIT;
        pkt[0x26] |= 0xC0;
        pkt[0x2A] |= 0x80;
        pkt[0x30] &= !LEFT_ARROW_BIT;
    }

    for zone_idx in 0..3 {
        let offset = zone_idx + 5;
        let (r, g, b) = colors[offset];
        pkt[(zone_idx * 22) + 11] = r;
        pkt[(zone_idx * 22) + 12] = g;
        pkt[(zone_idx * 22) + 13] = b;
    }

    pkt
}

/// Burst 4: zones 8-9 (ctrl-row, tab-row)
fn build_burst_four(colors: &[Color; 10]) -> [u8; PACKET_SIZE] {
    let mut pkt = new_packet();
    pkt[0x01] = 0x26;
    pkt[0x03] = 0x1C;
    pkt[0x05] = 0x0C;
    pkt[0x07] = 0x0C;
    pkt[0x09] = 0x0A;
    pkt[0x13] = 0x01;
    pkt[0x14] = 0x18;
    pkt[0x16] = 0x30;
    pkt[0x18] = 0x30;
    pkt[0x1A] = 0x30;
    pkt[0x1C] = 0x30;

    for zone_idx in 0..2 {
        let offset = zone_idx + 8;
        let (r, g, b) = colors[offset];
        pkt[(zone_idx * 22) + 16] = r;
        pkt[(zone_idx * 22) + 17] = g;
        pkt[(zone_idx * 22) + 18] = b;
    }

    pkt
}

/// Build a 10-slot color array from user-facing zone colors.
pub fn map_user_colors(
    user_colors: &[Color],
    variant: &Variant,
) -> [Color; 10] {
    let mut internal = [(0u8, 0u8, 0u8); 10];
    let mapping = variant.user_to_internal();
    for (user_idx, &color) in user_colors.iter().enumerate() {
        if user_idx < mapping.len() {
            internal[mapping[user_idx]] = color;
        }
    }
    internal
}

/// Generate rainbow colors for the given zone count.
pub fn rainbow_colors(zone_count: usize) -> Vec<Color> {
    (0..zone_count)
        .map(|i| {
            let hue = i as f64 / zone_count as f64;
            hsv_to_rgb(hue, 1.0, 1.0)
        })
        .collect()
}

fn hsv_to_rgb(h: f64, s: f64, v: f64) -> Color {
    let i = (h * 6.0).floor() as u32;
    let f = h * 6.0 - i as f64;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);

    let (r, g, b) = match i % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        5 => (v, p, q),
        _ => unreachable!(),
    };

    ((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::variants::VARIANTS;

    #[test]
    fn brightness_report_matches_minitkl_command() {
        for level in [0, 50, 100] {
            let mut expected = [0; 64];
            expected[..5].copy_from_slice(&[0x43, 0x82, 0x00, 0x41, level]);
            assert_eq!(build_brightness_packet(level), expected);
        }
    }

    #[test]
    fn brightness_query_and_reply_match_the_minitkl_capture() {
        let mut query = [0; PACKET_SIZE];
        query[..4].copy_from_slice(&[0x43, 0x81, 0x00, 0x40]);
        assert_eq!(build_brightness_query(), query);
        for level in [0, 1, 35, 100] {
            let mut reply = [0; PACKET_SIZE];
            reply[..4].copy_from_slice(&[0x43, 0x81, 0x00, level]);
            assert_eq!(setting_value_from_reply(READ_BRIGHTNESS, &reply), Some(level));
            let mut notification = [0; PACKET_SIZE];
            notification[..5].copy_from_slice(&[0x43, 0x81, 0x00, 0x01, level]);
            assert_eq!(setting_value_from_reply(WRITE_BRIGHTNESS, &notification), Some(level));
        }
        let mut notification = [0; PACKET_SIZE];
        notification[..5].copy_from_slice(&[0x43, 0x81, 0x00, 0x01, 35]);
        assert_eq!(setting_value_from_reply(READ_BRIGHTNESS, &notification), None);
        let mut acknowledgement = query;
        acknowledgement[1] = 0xe5;
        assert_eq!(setting_value_from_reply(READ_BRIGHTNESS, &acknowledgement), None);
    }

    #[test]
    fn profile_selection_and_readback_match_the_minitkl_capture() {
        let mut query = [0; PACKET_SIZE];
        query[..4].copy_from_slice(&[0x43, 0x81, 0x00, 0x44]);
        assert_eq!(build_profile_query(), query);
        let mut selection = [0; PACKET_SIZE];
        selection[..5].copy_from_slice(&[0x43, 0x82, 0x00, 0x45, 0x01]);
        assert_eq!(build_profile_packet(1), selection);

        let mut reply = [0; PACKET_SIZE];
        reply[..4].copy_from_slice(&[0x43, 0x81, 0x00, 0x01]);
        assert_eq!(setting_value_from_reply(READ_PROFILE, &reply), Some(1));
        reply[4] = 1;
        assert_eq!(setting_value_from_reply(WRITE_PROFILE, &reply), Some(1));
        assert_eq!(setting_value_from_reply(READ_PROFILE, &reply), None);
        reply[4] = PROFILE_COUNT;
        assert_eq!(setting_value_from_reply(WRITE_PROFILE, &reply), None);
    }

    #[test]
    fn profile_effect_edit_changes_only_the_captured_rgb_bytes() {
        for (size, effect, offset) in [(0x9B, 0x08, 27), (0x9C, 0x09, 28)] {
            let mut original = [0; PACKET_SIZE];
            original[..6].copy_from_slice(&[0x43, size, 0x00, 0x01, 0x03, effect]);
            original[24] = 0x64;
            original[offset - 1] = 0x02;
            original[offset..offset + 3].copy_from_slice(&[0xFF; 3]);
            let packet =
                ProfileLighting::Effect.write(profile_effect_with_color(original, (255, 0, 0)).unwrap());

            let mut expected = original;
            expected[3] = 0x37;
            expected[offset + 1..offset + 3].fill(0);
            assert_eq!(packet, expected);

            for mode in [0x00, 0x01] {
                let mut dynamic = original;
                dynamic[1] -= 3;
                dynamic[offset - 1] = mode;
                dynamic[offset..offset + 3].fill(0);
                let converted = profile_effect_with_color(dynamic, (255, 0, 0)).unwrap();
                assert_eq!(ProfileLighting::Effect.write(converted), expected);

                dynamic[offset] = 0x01;
                assert!(profile_effect_with_color(dynamic, (255, 0, 0)).is_none());
            }
        }
    }

    #[test]
    fn profile_effect_switch_uses_captured_defaults_and_preserves_a_known_type() {
        let index = 1;
        let none = empty_profile_effect(index);
        assert_eq!(&none[..5], &[0x43, 0x82, 0, 0x02, 1]);
        assert_eq!(&clear_profile_effect(index)[..5], &[0x43, 0x82, 0, 0x39, 1]);
        assert!(active_profile_effect(&none).is_none());

        let mut fade = ActiveEffect {
            kind: EffectKind::Fade,
            speed: 37,
            color: EffectColor::Rainbow,
        };
        let mut record = build_profile_effect(index, none, fade);
        assert_eq!(&record[..6], &[0x43, 0x98, 0, 1, index, 0x08]);
        assert_eq!(&record[6..22], &MINITKL_ISO_LEDS);
        assert_eq!(&record[24..27], &[37, 0, 0x00]);
        assert_eq!(active_profile_effect(&record), Some(fade));

        record[6] = 1; // Preserve a reactive effect assigned to a subset of the keyboard.
        fade.color = EffectColor::Fixed((0x12, 0x34, 0x56));
        let fixed = build_profile_effect(index, record, fade);
        assert_eq!(fixed[1], 0x9b);
        assert_eq!(fixed[6], 1);
        assert_eq!(&fixed[26..30], &[0x02, 0x12, 0x34, 0x56]);
        assert_eq!(active_profile_effect(&fixed), Some(fade));

        let mut line = ActiveEffect {
            kind: EffectKind::Line,
            speed: 100,
            color: EffectColor::Fixed((0xff, 0, 0)),
        };
        let line_fixed = build_profile_effect(index, fixed, line);
        assert_eq!(line_fixed[1], 0x9c);
        assert_eq!(&line_fixed[6..22], &MINITKL_ISO_LEDS);
        assert_eq!(&line_fixed[24..31], &[100, 0, 0x03, 0x02, 0xff, 0, 0]);

        line.color = EffectColor::Random;
        let line_random = build_profile_effect(index, line_fixed, line);
        assert_eq!(line_random[1], 0x99);
        assert_eq!(&line_random[26..31], &[0x03, 0x01, 0, 0, 0]);
        assert_eq!(active_profile_effect(&line_random), Some(line));
    }

    #[test]
    fn profile_background_preserves_other_leds_across_multiple_reports() {
        let mut original = vec![1, 2];
        let mut accent = [0; MASK_SIZE];
        accent[11] = 8;
        let mut rest = MINITKL_ISO_LEDS;
        rest[11] &= !accent[11];
        append_static_zone(&mut original, accent, (0x51, 0, 0x7a));
        append_static_zone(&mut original, rest, (0, 0, 0xff));

        let mut zone = [0; MASK_SIZE];
        zone[0] = 0xff;
        zone[15] = 0x80; // An unused bit must not become an LED in the onboard record.
        let edited = profile_background_with_zone_color(&original, zone, (0x10, 0x83, 0xf5))
            .unwrap();
        let mut expected = original.clone();
        expected[2 + ZONE_SIZE + 1] = 0;
        zone[15] = 0;
        append_static_zone(&mut expected, zone, (0x10, 0x83, 0xf5));
        assert_eq!(edited, expected);

        let packets = build_profile_base_packets(&edited).unwrap();
        assert_eq!(packets.len(), 2);
        assert_eq!(&packets[0][..5], &[0x43, 0xbd, 1, 0x30, 2]);
        assert_eq!(&packets[1][..3], &[0x43, 7, 0]);
        assert_eq!(&profile_fragment(&packets[0], 1, true).unwrap()[1..], &edited[1..61]);
        assert_eq!(profile_fragment(&packets[1], 0, false).unwrap(), &edited[61..]);

        let restored = profile_background_with_zone_color(&edited, zone, (0, 0, 0xff)).unwrap();
        assert_eq!(restored, original);
        original[2] = 5; // Animated background.
        assert!(profile_background_with_zone_color(&original, zone, (0, 0, 0)).is_none());
    }

    #[test]
    fn init_packets_have_correct_headers() {
        let [p1, p2] = build_init_packets();
        assert_eq!(p1[0], 0x43);
        assert_eq!(p1[1], 0x81);
        assert_eq!(p1[3], 0x84);
        assert_eq!(p2[0], 0x43);
        assert_eq!(p2[1], 0x81);
        assert_eq!(p2[3], 0x86);
    }

    #[test]
    fn color_packets_place_rgb_correctly() {
        let tkl = &VARIANTS[0]; // TKL ANSI
        let mut colors = [(0u8, 0u8, 0u8); 10];
        colors[0] = (255, 0, 0); // zone 0: esc-row

        let pkts = build_color_packets(&colors, tkl);

        // Burst 1, zone 0: color at offsets 23,24,25
        assert_eq!(pkts[0][23], 255);
        assert_eq!(pkts[0][24], 0);
        assert_eq!(pkts[0][25], 0);
    }

    #[test]
    fn all_packets_start_with_report_id() {
        let tkl = &VARIANTS[0];
        let colors = [(128, 64, 32); 10];
        let pkts = build_color_packets(&colors, tkl);
        for pkt in &pkts {
            assert_eq!(pkt[0], 0x43);
        }
    }

    #[test]
    fn rainbow_produces_correct_count() {
        assert_eq!(rainbow_colors(8).len(), 8);
        assert_eq!(rainbow_colors(10).len(), 10);
    }

    #[test]
    fn diagnostic_frame_lights_only_the_requested_led() {
        let variant = &VARIANTS[5];
        for led in [0, 60, 93, LAST_LED] {
            let mut packets = build_led_test_packets(led, (17, 34, 51), variant);
            assert_eq!(&packets[3][38..41], &[17, 34, 51]);
            assert_eq!(&packets[0][..5], &[0x43, 0xBD, 0x03, 0x10, 0x01]);
            for zone in 0..ZONE_COUNT {
                for byte in 0..MASK_SIZE {
                    let target = if byte == usize::from(led / 8) { 1 << (led % 8) } else { 0 };
                    let expected = match zone {
                        0 => !target,
                        9 => target,
                        _ => 0,
                    };
                    assert_eq!(*mask_byte(&mut packets, zone, byte), expected);
                }
            }
        }
    }

    #[test]
    fn reassignment_removes_the_led_from_every_previous_zone() {
        let variant = &VARIANTS[5];
        let led = 14;
        let mut packets = build_color_packets(&[(0, 0, 0); ZONE_COUNT], variant);
        *mask_byte(&mut packets, 6, 1) |= 0x40; // Simulate overlapping legacy masks.
        assert_ne!(*mask_byte(&mut packets, 6, 1) & 0x40, 0);
        assert_ne!(*mask_byte(&mut packets, 7, 1) & 0x40, 0);
        move_led(&mut packets, led, 9);
        for zone in 0..ZONE_COUNT {
            assert_eq!(*mask_byte(&mut packets, zone, 1) & 0x40 != 0, zone == 9);
        }
    }

    #[test]
    fn black_zone_extends_the_last_report_and_keeps_other_colors() {
        let variant = &VARIANTS[5];
        let mut packets = build_color_packets(&[(17, 34, 51); ZONE_COUNT], variant);
        append_black_zone(&mut packets, &[14, 93]);
        assert_eq!(packets[3][1], 0x3c);
        assert_eq!(packets[3][41], 0x01);
        assert_eq!(&packets[3][38..41], &[17, 34, 51]);
        assert_eq!(&packets[3][60..63], &[0, 0, 0]);
        for zone in 0..=ZONE_COUNT {
            assert_eq!(*mask_byte(&mut packets, zone, 1) & 0x40 != 0, zone == ZONE_COUNT);
            assert_eq!(*mask_byte(&mut packets, zone, 11) & 0x20 != 0, zone == ZONE_COUNT);
        }
    }

    #[test]
    fn mapping_byte_differs_for_iso() {
        let ansi = &VARIANTS[0]; // TKL ANSI
        let iso = &VARIANTS[1]; // TKL ISO
        let colors = [(255, 255, 255); 10];

        let ansi_pkts = build_color_packets(&colors, ansi);
        let iso_pkts = build_color_packets(&colors, iso);

        assert_eq!(ansi_pkts[0][0x0D], 0x01);
        assert_eq!(iso_pkts[0][0x0D], 0x03);
    }

    #[test]
    fn minitkl_uses_compact_navigation_and_arrow_masks() {
        let packets = |pid| {
            let variant = VARIANTS.iter().find(|variant| variant.pid == pid).unwrap();
            let mut colors = [(0, 0, 0); 10];
            colors[7] = (18, 52, 86);
            build_color_packets(&colors, variant)
        };

        for (minitkl, tkl) in [(0x2105, 0x2104), (0x2108, 0x2107)] {
            let mut expected = packets(tkl);
            expected[2][0x10] = 0x00;
            expected[2][0x1A] = 0x60;
            expected[2][0x26] = 0xF0;
            expected[2][0x2A] = 0xE0;
            expected[2][0x30] = 0x14;
            assert_eq!(packets(minitkl), expected);
        }
        assert_eq!(packets(0x2137), packets(0x2107));
        let zones = default_led_zones(&VARIANTS[5]);
        for led in [13, 14, 15, 46, 47] {
            assert_eq!(zones[led], "nav-cluster");
        }
    }
}
