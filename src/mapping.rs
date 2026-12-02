use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config;
use crate::protocol::LAST_LED;
use crate::variants::Variant;

#[derive(Debug, Deserialize, Serialize)]
pub struct Assignment {
    pub led: u8,
    pub zone: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
}

impl Assignment {
    fn validate(&self, variant: &Variant) -> io::Result<()> {
        if self.led > LAST_LED {
            return Err(invalid(format!("Numéro de LED invalide : {}", self.led)));
        }
        match self.zone.as_deref() {
            Some(zone) if variant.zone_name_to_user_index(zone).is_none() => {
                Err(invalid(format!("Zone inconnue : {zone}")))
            }
            _ => Ok(()),
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct Mapping {
    pub keys: BTreeMap<String, Assignment>,
}

fn path(variant: &Variant) -> PathBuf {
    config::dirs_fallback().join(format!("mapping-{:04x}.toml", variant.pid))
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

pub fn load(variant: &Variant) -> io::Result<Mapping> {
    let contents = match fs::read_to_string(path(variant)) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Mapping::default()),
        Err(error) => return Err(error),
    };
    let mapping: Mapping = toml::from_str(&contents).map_err(|error| invalid(error.to_string()))?;
    validate(&mapping, variant)?;
    Ok(mapping)
}

fn validate(mapping: &Mapping, variant: &Variant) -> io::Result<()> {
    let mut seen = HashSet::new();
    for assignment in mapping.keys.values() {
        assignment.validate(variant)?;
        if !seen.insert(assignment.led) {
            return Err(invalid(format!(
                "La LED {} est affectée plusieurs fois.",
                assignment.led
            )));
        }
    }
    Ok(())
}

pub fn update(variant: &Variant, key: String, assignment: Option<Assignment>) -> io::Result<()> {
    edit(variant, |mapping| {
        if let Some(assignment) = assignment {
            if mapping
                .keys
                .iter()
                .any(|(position, saved)| position != &key && saved.led == assignment.led)
            {
                return Err(invalid(format!(
                    "La LED {} est déjà associée à une autre touche. Utilisez Échanger si les deux numéros sont connus.",
                    assignment.led
                )));
            }
            mapping.keys.insert(key, assignment);
        } else {
            mapping.keys.remove(&key);
        }
        Ok(())
    })
    .map(drop)
}

pub fn swap(variant: &Variant, first: (String, u8), second: (String, u8)) -> io::Result<Mapping> {
    if first.0 == second.0 || first.1 == second.1 {
        return Err(invalid(
            "Sélectionnez deux touches avec des numéros de LED différents.",
        ));
    }

    edit(variant, |mapping| {
        for (key, expected_led) in [&first, &second] {
            if mapping
                .keys
                .get(key)
                .is_some_and(|saved| saved.led != *expected_led)
            {
                return Err(invalid(
                    "Le mappage a changé. Fermez le diagnostic et cliquez sur Actualiser.",
                ));
            }
        }
        let next_leds = [second.1, first.1];
        for ((key, _), led) in [first, second].into_iter().zip(next_leds) {
            mapping
                .keys
                .entry(key)
                .and_modify(|assignment| assignment.led = led)
                .or_insert(Assignment {
                    led,
                    zone: None,
                    off: false,
                });
        }
        Ok(())
    })
}

fn edit(
    variant: &Variant,
    change: impl FnOnce(&mut Mapping) -> io::Result<()>,
) -> io::Result<Mapping> {
    let path = path(variant);
    let dir = config::dirs_fallback();
    fs::create_dir_all(&dir)?;
    let lock = File::open(dir)?;
    // Serialize read-modify-write updates from multiple GUI instances.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(io::Error::last_os_error());
    }

    let mut mapping = load(variant)?;
    change(&mut mapping)?;
    validate(&mapping, variant)?;

    let data = toml::to_string(&mapping).map_err(io::Error::other)?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = file
        .write_all(data.as_bytes())
        .and_then(|_| fs::rename(&temporary, &path));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result.map(|()| mapping)
}
