mod colors;
mod config;
mod device;
mod gui;
mod mapping;
mod protocol;
mod service;
mod variants;

use std::collections::HashMap;
use std::process;

use clap::{Args, Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(
    name = "nzxt-lightctl",
    version,
    about = "Linux LED controller for NZXT Function keyboards",
    after_help = "COLORS:\n  \
        Use hex codes (ff0000) or names: red, green, blue, white, purple,\n  \
        cyan, yellow, orange, pink, magenta, teal, lime, coral, ice, gold, lavender"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Args)]
struct LightingOptions {
    #[arg(long, hide = true, value_parser = clap::value_parser!(u8).range(1..=protocol::PROFILE_COUNT as i64))]
    profile: Option<u8>,

    /// Brightness percentage on the original Function MiniTKL
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=protocol::MAX_BRIGHTNESS as i64))]
    brightness: Option<u8>,

    /// Save this setting to config for auto-apply
    #[arg(long)]
    save: bool,

    #[arg(
        long, hide = true, requires = "save", conflicts_with = "brightness",
        value_parser = clap::value_parser!(u8).range(0..=protocol::MAX_BRIGHTNESS as i64)
    )]
    save_brightness: Option<u8>,
}

#[derive(Subcommand)]
enum Commands {
    /// Open the graphical lighting controller
    Gui {
        #[arg(long, hide = true)]
        state: bool,
    },
    #[command(hide = true)]
    GuiProfile {
        #[arg(value_parser = clap::value_parser!(u8).range(1..=protocol::PROFILE_COUNT as i64))]
        number: Option<u8>,
    },
    #[command(hide = true)]
    GuiEffect {
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=protocol::PROFILE_COUNT as i64))]
        profile: u8,
        #[arg(long, value_enum)]
        kind: Option<GuiEffectKind>,
        #[arg(long, requires = "kind", value_parser = clap::value_parser!(u8).range(
            protocol::MIN_EFFECT_SPEED as i64..=protocol::MAX_EFFECT_SPEED as i64
        ))]
        speed: Option<u8>,
        #[arg(long, requires = "kind")]
        color: Option<String>,
    },
    #[command(hide = true)]
    GuiLed {
        #[arg(long)]
        pid: u16,
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=protocol::LAST_LED as i64))]
        led: u8,
        #[arg(long)]
        color: String,
    },
    #[command(hide = true)]
    GuiMap {
        #[arg(long)]
        pid: u16,
        #[arg(long)]
        key: String,
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=protocol::LAST_LED as i64))]
        led: Option<u8>,
        #[arg(long, requires = "led")]
        zone: Option<String>,
        #[arg(long, requires = "led")]
        off: bool,
    },
    #[command(hide = true)]
    GuiSwap {
        #[arg(long)]
        pid: u16,
        #[arg(long)]
        key: String,
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=protocol::LAST_LED as i64))]
        led: u8,
        #[arg(long)]
        other_key: String,
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=protocol::LAST_LED as i64))]
        other_led: u8,
    },
    /// Set LED colors (hex or named: red, blue, purple, etc.)
    Set {
        /// Color for all zones (hex or name)
        #[arg(short, long)]
        color: Option<String>,

        /// Rainbow pattern across zones
        #[arg(long)]
        rainbow: bool,

        /// Set a specific zone: --zone <name> <color>
        #[arg(short, long, num_args = 2, action = clap::ArgAction::Append)]
        zone: Vec<String>,

        #[arg(long, hide = true, requires_all = ["profile", "zone"], conflicts_with = "rainbow")]
        profile_zone: Vec<String>,

        #[command(flatten)]
        options: LightingOptions,
    },
    /// Turn off all LEDs
    Off {
        #[command(flatten)]
        options: LightingOptions,
    },
    /// Read or set brightness on the original Function MiniTKL (0–100%)
    Brightness {
        #[arg(value_parser = clap::value_parser!(u8).range(0..=protocol::MAX_BRIGHTNESS as i64))]
        level: Option<u8>,
    },
    /// Set the fixed Fondu or Ligne effect color in the active MiniTKL profile
    ProfileEffectColor { color: String },
    /// Save a background color in the active MiniTKL ISO profile
    ProfileBackgroundColor {
        color: String,
        /// Color only this zone of an existing fixed background
        #[arg(long)]
        zone: Option<String>,
    },
    /// Apply saved config
    Apply,
    /// List zones for the detected keyboard
    Zones,
    /// Show device info and current config
    Status,
    /// List available named colors
    Colors,
    /// Install udev rule and systemd service (requires root)
    InstallService,
    /// Remove udev rule and systemd service (requires root)
    UninstallService,
}

#[derive(Clone, Copy, ValueEnum)]
enum GuiEffectKind {
    None,
    Fade,
    Line,
}

fn main() {
    let cli = Cli::parse();

    if let Err(e) = run(cli) {
        eprintln!("Error: {e}");
        process::exit(1);
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    match cli.command {
        Commands::Gui { state } => {
            if state {
                gui::print_state()?;
            } else {
                gui::launch()?;
            }
        }

        Commands::GuiProfile { number } => {
            let mut device = device::Device::detect()?.open()?;
            let active = match number {
                Some(number) => device.select_profile(number)?,
                None => device.profile()?,
            };
            println!("{active}");
        }

        Commands::GuiEffect { profile, kind, speed, color } => {
            use device::ProfileEffectCommand;
            use protocol::{ActiveEffect, EffectColor, EffectKind};

            let command = match kind {
                None => ProfileEffectCommand::Read,
                Some(GuiEffectKind::None) => ProfileEffectCommand::Disable,
                Some(kind) => {
                    let kind = match kind {
                        GuiEffectKind::Fade => EffectKind::Fade,
                        GuiEffectKind::Line => EffectKind::Line,
                        GuiEffectKind::None => unreachable!(),
                    };
                    let speed = speed.ok_or("Indiquez la vitesse de l’effet.")?;
                    let color = match color.as_deref().ok_or("Indiquez la couleur de l’effet.")? {
                        "rainbow" => EffectColor::Rainbow,
                        "random" => EffectColor::Random,
                        value => EffectColor::Fixed(colors::resolve_color(value)?),
                    };
                    ProfileEffectCommand::Set(ActiveEffect { kind, speed, color })
                }
            };
            let record = device::Device::detect()?.open()?.profile_effect(profile, command)?;
            gui::print_effect(&record)?;
        }

        Commands::GuiLed { pid, led, color } => {
            let device = device::Device::detect()?;
            if device.variant.pid != pid {
                return Err("Le modèle détecté a changé. Actualisez la détection.".into());
            }
            let color = colors::resolve_color(&color)?;
            device.open()?.test_led(led, color)?;
        }

        Commands::GuiMap { pid, key, led, zone, off } => {
            let variant = variants::VARIANTS
                .iter()
                .find(|variant| variant.pid == pid)
                .ok_or("Modèle de clavier inconnu.")?;
            let assignment = led.map(|led| mapping::Assignment { led, zone, off });
            mapping::update(variant, key, assignment)?;
        }

        Commands::GuiSwap { pid, key, led, other_key, other_led } => {
            let variant = variants::VARIANTS
                .iter()
                .find(|variant| variant.pid == pid)
                .ok_or("Modèle de clavier inconnu.")?;
            let mapping = mapping::swap(variant, (key, led), (other_key, other_led))?;
            print!("{}", toml::to_string(&mapping)?);
        }

        Commands::Set {
            color,
            rainbow,
            zone,
            profile_zone,
            options,
        } => {
            let dev = device::Device::detect()?;
            let variant = dev.variant;

            let (frame, mut cfg) = if rainbow {
                let user_colors = protocol::rainbow_colors(variant.zone_count);
                let internal = protocol::map_user_colors(&user_colors, variant);
                (internal, config::Config::rainbow())
            } else if !zone.is_empty() {
                let mut internal = [(0u8, 0u8, 0u8); 10];
                let mut zone_map = HashMap::new();
                let mapping = variant.user_to_internal();

                for pair in zone.chunks(2) {
                    let (zone_name, color_str) = (&pair[0], &pair[1]);
                    let user_idx = resolve_zone(zone_name, variant)?;
                    let rgb = colors::resolve_color(color_str)
                        .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
                    if user_idx < mapping.len() {
                        internal[mapping[user_idx]] = rgb;
                    }
                    zone_map.insert(
                        variant.zone_names[user_idx].to_string(),
                        color_str.clone(),
                    );
                }
                (internal, config::Config::per_zone(zone_map))
            } else if let Some(ref color_str) = color {
                let rgb = colors::resolve_color(color_str)
                    .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
                let internal = [rgb; 10];
                (internal, config::Config::solid(color_str))
            } else {
                return Err("Specify --color, --rainbow, or --zone".into());
            };

            let mut open = dev.open()?;
            if let Some(profile) = options.profile {
                let zone_edits = profile_zone
                    .iter()
                    .map(|name| resolve_zone(name, variant))
                    .collect::<Result<Vec<_>, _>>()?;
                let zones: Vec<_> = variant
                    .user_to_internal()
                    .iter()
                    .enumerate()
                    .filter(|&(index, _)| {
                        rainbow || cfg.zones.as_ref().is_some_and(|colors| {
                            colors.contains_key(variant.zone_names[index])
                                && (zone_edits.is_empty() || zone_edits.contains(&index))
                        })
                    })
                    .map(|(index, &slot)| (index, frame[slot]))
                    .collect();
                if zone_edits.iter().any(|edit| !zones.iter().any(|&(index, _)| index == *edit)) {
                    return Err("Indiquez une couleur pour chaque zone à modifier.".into());
                }
                let background = if cfg.mode == "solid" {
                    device::ProfileBackground::Solid(frame[0])
                } else {
                    device::ProfileBackground::Zones {
                        colors: &zones,
                        replace: zone_edits.is_empty() && zones.len() == variant.zone_count,
                    }
                };
                println!("{}", open.set_profile_background(Some(profile), background)?);
                if let Some(level) = options.brightness {
                    open.set_brightness(level)?;
                }
            } else {
                open.send_colors(&frame, options.brightness)?;
                eprintln!("LEDs updated on {}", variant.name);
            }

            if options.save {
                cfg.brightness = options.brightness.or(options.save_brightness);
                config::save(&cfg)?;
            }
        }

        Commands::Off { options } => {
            let dev = device::Device::detect()?;
            let mut open = dev.open()?;
            if let Some(profile) = options.profile {
                let background = device::ProfileBackground::Solid((0, 0, 0));
                println!("{}", open.set_profile_background(Some(profile), background)?);
                if let Some(level) = options.brightness {
                    open.set_brightness(level)?;
                }
            } else {
                open.send_colors(&[(0, 0, 0); 10], options.brightness)?;
                eprintln!("LEDs off on {}", dev.variant.name);
            }

            if options.save {
                let mut cfg = config::Config::off();
                cfg.brightness = options.brightness.or(options.save_brightness);
                config::save(&cfg)?;
            }
        }

        Commands::Brightness { level } => {
            let dev = device::Device::detect()?;
            let mut open = dev.open()?;
            if let Some(level) = level {
                open.set_brightness(level)?;
                eprintln!("Brightness set to {level}% on {}", dev.variant.name);
            } else {
                println!("{}", open.brightness()?);
            }
        }

        Commands::ProfileEffectColor { color } => {
            let color = colors::resolve_color(&color)?;
            let device = device::Device::detect()?;
            println!("{}", device.open()?.set_profile_effect_color(color)?);
        }

        Commands::ProfileBackgroundColor { color, zone } => {
            let color = colors::resolve_color(&color)?;
            let device = device::Device::detect()?;
            let mut open = device.open()?;
            let active = if let Some(zone) = zone {
                let zones = [(resolve_zone(&zone, device.variant)?, color)];
                let background = device::ProfileBackground::Zones { colors: &zones, replace: false };
                open.set_profile_background(None, background)?
            } else {
                open.set_profile_background(None, device::ProfileBackground::Solid(color))?
            };
            println!("{active}");
        }

        Commands::Apply => {
            let cfg = config::load()?;
            let dev = device::Device::detect()?;
            let colors = config::resolve_colors(&cfg, dev.variant)?;
            let brightness = cfg.brightness.filter(|_| dev.variant.is_function_minitkl());
            let mut open = dev.open()?;
            open.send_colors(&colors, brightness)?;
            eprintln!("Applied saved config to {}", dev.variant.name);
        }

        Commands::Zones => {
            let dev = device::Device::detect()?;
            println!("{} — {} zones:", dev.variant.name, dev.variant.zone_count);
            for label in dev.variant.zone_labels {
                println!("  {label}");
            }
        }

        Commands::Status => {
            let dev = device::Device::detect()?;
            println!("Device:    {}", dev.variant.name);
            println!("PID:       0x{:04X}", dev.variant.pid);
            println!("Path:      {}", dev.path().display());
            println!("Zones:     {}", dev.variant.zone_count);

            match config::load() {
                Ok(cfg) => {
                    println!("Config:    mode={}", cfg.mode);
                    if let Some(ref c) = cfg.color {
                        println!("           color={c}");
                    }
                    if let Some(level) = cfg.brightness {
                        println!("           brightness={level}%");
                    }
                    if let Some(ref zones) = cfg.zones {
                        for (name, color) in zones {
                            println!("           {name}={color}");
                        }
                    }
                }
                Err(_) => println!("Config:    (none saved)"),
            }
        }

        Commands::Colors => {
            println!("Available named colors:");
            for (name, (r, g, b)) in colors::NAMED_COLORS {
                println!("  {name:<12} #{r:02x}{g:02x}{b:02x}");
            }
        }

        Commands::InstallService => {
            service::install()?;
        }

        Commands::UninstallService => {
            service::uninstall()?;
        }
    }

    Ok(())
}

fn resolve_zone(
    input: &str,
    variant: &variants::Variant,
) -> Result<usize, Box<dyn std::error::Error>> {
    if let Some(idx) = variant.zone_name_to_user_index(input) {
        return Ok(idx);
    }
    if let Ok(idx) = input.parse::<usize>() {
        if idx < variant.zone_count {
            return Ok(idx);
        }
        return Err(format!(
            "Zone index {idx} out of range (0-{})",
            variant.zone_count - 1
        )
        .into());
    }
    Err(format!(
        "Unknown zone '{input}'. Run 'nzxt-lightctl zones' to list available zones."
    )
    .into())
}
