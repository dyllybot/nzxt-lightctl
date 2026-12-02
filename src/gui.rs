use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;

use serde::Serialize;

use crate::config::{self, Config};
use crate::device::Device;
use crate::mapping::{self, Mapping};
use crate::protocol::{self, Color, EffectColor, EffectKind};
use crate::variants::{VARIANTS, Variant};

#[derive(Serialize)]
struct State {
    device: Option<&'static str>,
    pid: Option<u16>,
    brightness_supported: Option<bool>,
    device_brightness: Option<u8>,
    active_profile: Option<u8>,
    device_error: Option<String>,
    config_error: Option<String>,
    layout: &'static str,
    led_zones: Vec<&'static str>,
    mapping: Mapping,
    mapping_error: Option<String>,
    saved: Option<Saved>,
    palette: Vec<Swatch>,
    zones: Vec<Swatch>,
}

#[derive(Serialize)]
struct Saved {
    mode: String,
    brightness: Option<u8>,
    colors: Vec<String>,
}

#[derive(Serialize)]
struct Swatch {
    name: &'static str,
    color: String,
}

#[derive(Serialize)]
struct Effect {
    kind: &'static str,
    speed: Option<u8>,
    color_mode: Option<&'static str>,
    color: Option<String>,
}

pub fn print_effect(record: &[u8; protocol::PACKET_SIZE]) -> Result<(), toml::ser::Error> {
    let effect = if let Some(effect) = protocol::active_profile_effect(record) {
        let kind = match effect.kind {
            EffectKind::Fade => "fade",
            EffectKind::Line => "line",
        };
        let (color_mode, color) = match effect.color {
            EffectColor::Rainbow => ("rainbow", None),
            EffectColor::Random => ("random", None),
            EffectColor::Fixed(color) => ("fixed", Some(hex(color))),
        };
        Effect { kind, speed: Some(effect.speed), color_mode: Some(color_mode), color }
    } else {
        let kind = if *record == protocol::empty_profile_effect(record[4]) {
            "none"
        } else {
            "unknown"
        };
        Effect { kind, speed: None, color_mode: None, color: None }
    };
    print!("{}", toml::to_string(&effect)?);
    Ok(())
}

pub fn launch() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let error = Command::new("python3")
        .args(["-c", include_str!("gui.py")])
        .arg(exe)
        .exec();
    Err(io::Error::new(
        error.kind(),
        format!("Cannot start Python 3: {error}"),
    ))
}

pub fn print_state() -> Result<(), Box<dyn std::error::Error>> {
    let config = match config::load() {
        Ok(config) => Ok(Some(config)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    };

    let (device, device_error, device_brightness, active_profile) = match Device::detect() {
        Ok(device) => {
            let (error, brightness, profile) = match device.open() {
                Ok(mut open) if device.variant.is_function_minitkl() => {
                    let profile = open.profile().ok();
                    (None, open.brightness().ok(), profile)
                }
                Ok(_) => (None, None, None),
                Err(error) => (Some(error), None, None),
            };
            let error = error.map(|error| match error.kind() {
                io::ErrorKind::PermissionDenied => concat!(
                    "Accès au clavier refusé. Installez la règle udev ",
                    "70-nzxt-lightctl.rules décrite dans le README, puis rebranchez le clavier."
                )
                .into(),
                io::ErrorKind::NotFound => concat!(
                    "Le périphérique du clavier est inaccessible. Vérifiez le branchement, ",
                    "puis cliquez sur Actualiser."
                )
                .into(),
                _ => error.to_string(),
            });
            (Some(device.variant), error, brightness, profile)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => (None, None, None, None),
        Err(error) => (None, Some(error.to_string()), None, None),
    };

    let variant = device.unwrap_or_else(|| {
        let full_size = config
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .and_then(|config| config.zones.as_ref())
            .is_some_and(|zones| {
                zones.contains_key("numpad-upper") || zones.contains_key("numpad-lower")
            });
        let zone_count = if full_size { 10 } else { 8 };
        VARIANTS
            .iter()
            .find(|variant| variant.zone_count == zone_count)
            .unwrap_or(&VARIANTS[0])
    });

    let (saved, config_error) = match config.and_then(|config| {
        config
            .map(|config| saved_colors(config, variant))
            .transpose()
    }) {
        Ok(saved) => (saved, None),
        Err(error) => (None, Some(error.to_string())),
    };

    let (mapping, mapping_error) = match device.map(mapping::load).transpose() {
        Ok(mapping) => (mapping.unwrap_or_default(), None),
        Err(error) => (Mapping::default(), Some(error.to_string())),
    };

    let state = State {
        device: device.map(|variant| variant.name),
        pid: device.map(|variant| variant.pid),
        brightness_supported: device.map(Variant::is_function_minitkl),
        device_brightness,
        active_profile,
        device_error,
        config_error,
        layout: match variant.pid {
            0x2105 => "minitkl-ansi",
            0x2108 => "minitkl-iso",
            _ => "standard",
        },
        led_zones: protocol::default_led_zones(variant),
        mapping,
        mapping_error,
        saved,
        palette: crate::colors::NAMED_COLORS
            .iter()
            .map(|&(name, color)| Swatch {
                name,
                color: hex(color),
            })
            .collect(),
        zones: variant
            .zone_names
            .iter()
            .zip(protocol::rainbow_colors(variant.zone_count))
            .map(|(&name, color)| Swatch {
                name,
                color: hex(color),
            })
            .collect(),
    };
    print!("{}", toml::to_string(&state)?);
    Ok(())
}

fn saved_colors(config: Config, variant: &Variant) -> io::Result<Saved> {
    let internal = config::resolve_colors(&config, variant)?;
    Ok(Saved {
        mode: config.mode,
        brightness: config.brightness,
        colors: variant
            .user_to_internal()
            .iter()
            .map(|&index| hex(internal[index]))
            .collect(),
    })
}

fn hex((r, g, b): Color) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}
