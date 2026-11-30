//! Equalizer presets: bands saved under a name, all of them in one
//! `eq-presets.toml` beside the config file, so that a name is never a path.
//! A preset that cannot be used is left out of the list rather than hiding
//! the rest, and kept in the file as it was.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::ops::RangeInclusive;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use parametric_eq::{Band, FREQUENCIES, GAINS, Preset, QS, starting_bands};
use serde::{Deserialize, Serialize};

use super::Paths;
use super::audio_graph::write_atomically;

/// The longest a preset's name can be, in characters.
const LONGEST_NAME: usize = 64;

impl Paths {
    fn eq_presets_file(&self) -> PathBuf {
        self.config_file.with_file_name("eq-presets.toml")
    }
}

/// The file's contents, each preset read on its own.
#[derive(Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    presets: Vec<toml::Value>,
}

/// `preset` as an equalizer takes it: its name trimmed, each value in its
/// range, and as many bands as a new equalizer has, the missing ones as a new
/// equalizer's; none when it has no name or a band no filter can be built
/// from.
fn usable(preset: Preset) -> Option<Preset> {
    let Preset { name, bands } = preset;
    let name = name.trim().to_string();
    if name.is_empty() || !bands.iter().all(Band::is_valid) {
        return None;
    }
    let within = |value: f32, range: RangeInclusive<f32>| value.clamp(*range.start(), *range.end());
    let (start, given) = (starting_bands(), bands.len());
    let count = start.len();
    let bands = bands
        .into_iter()
        .map(|band| Band {
            frequency: within(band.frequency, FREQUENCIES),
            gain_db: within(band.gain_db, GAINS),
            q: within(band.q, QS),
            ..band
        })
        .chain(start.into_iter().skip(given))
        .take(count)
        .collect();
    Some(Preset { name, bands })
}

/// What the file holds; nothing when there is no file.
fn stored(paths: &Paths) -> Result<Stored> {
    let file = paths.eq_presets_file();
    match fs::read_to_string(&file) {
        Ok(text) => {
            toml::from_str(&text).with_context(|| format!("failed to parse {}", file.display()))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Stored::default()),
        Err(error) => Err(error).with_context(|| format!("failed to read {}", file.display())),
    }
}

/// The presets saved, in the order of their names. Of two with one name, the
/// first counts.
pub fn eq_presets(paths: &Paths) -> Result<Vec<Preset>> {
    let mut seen = HashSet::new();
    let mut presets = stored(paths)?
        .presets
        .into_iter()
        .filter_map(|value| value.try_into::<Preset>().ok())
        .filter_map(usable)
        .filter(|preset| seen.insert(preset.name.clone()))
        .collect::<Vec<_>>();
    presets.sort_by_key(|preset| preset.name.to_lowercase());
    Ok(presets)
}

/// Save `preset` in place of any of its name, and return the presets saved
/// since. Its name is trimmed, and must be there and not too long.
pub fn save_eq_preset(paths: &Paths, preset: Preset) -> Result<Vec<Preset>> {
    let name = preset.name.trim();
    if name.is_empty() {
        bail!("a preset needs a name");
    }
    if name.chars().count() > LONGEST_NAME {
        bail!("a preset's name can be at most {LONGEST_NAME} characters long");
    }
    let preset = usable(preset).context("the equalizer has a band no filter can be built from")?;
    let _lock = super::lock_dir(&paths.config_file)?;
    let mut kept = stored(paths)?;
    kept.presets.retain(|value| {
        value
            .get("name")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            != Some(&preset.name)
    });
    kept.presets
        .push(toml::Value::try_from(&preset).context("failed to write the preset")?);
    let text = toml::to_string_pretty(&kept).context("failed to write the presets")?;
    write_atomically(&paths.eq_presets_file(), text.as_bytes())?;
    eq_presets(paths)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use parametric_eq::{Band, Preset, Shape, starting_bands};

    use super::{eq_presets, save_eq_preset};
    use crate::config::Paths;

    fn scratch(name: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!("limen-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Paths {
            socket: dir.join("limen.sock"),
            log_file: dir.join("daemon.log"),
            cache_dir: dir.join("cache"),
            config_file: dir.join("config.toml"),
        }
    }

    /// A new equalizer's bands, with band `index` raised by `gain_db`.
    fn raised(index: usize, gain_db: f32) -> Vec<Band> {
        let mut bands = starting_bands();
        bands[index].gain_db = gain_db;
        bands
    }

    fn preset(name: &str, bands: Vec<Band>) -> Preset {
        Preset {
            name: name.to_string(),
            bands,
        }
    }

    #[test]
    fn presets_are_listed_by_name_and_one_saved_under_a_name_replaces_it() {
        let paths = scratch("eq-presets-replace");
        let none = eq_presets(&paths).unwrap();
        save_eq_preset(&paths, preset("Warm", raised(0, 3.))).unwrap();
        save_eq_preset(&paths, preset("bright", raised(3, 4.))).unwrap();
        let saved = save_eq_preset(&paths, preset(" Warm ", raised(0, -2.))).unwrap();
        assert_eq!(
            (none, saved, eq_presets(&paths).unwrap().len()),
            (
                vec![],
                vec![
                    preset("bright", raised(3, 4.)),
                    preset("Warm", raised(0, -2.))
                ],
                2
            )
        );
    }

    #[test]
    fn a_preset_that_cannot_be_used_is_left_out_but_kept_and_the_rest_fit_an_equalizer() {
        let paths = scratch("eq-presets-unusable");
        fs::write(
            paths.config_file.with_file_name("eq-presets.toml"),
            r#"
[[presets]]
name = "Voice"
bands = [
  { shape = "bell", frequency = 50000.0, gain_db = 40.0, q = 1.0 },
]

[[presets]]
name = "Broken"
bands = [{ shape = "bell", frequency = 1000.0, q = 0.0 }]

[[presets]]
name = "No bands"
"#,
        )
        .unwrap();
        let read = eq_presets(&paths).unwrap();
        save_eq_preset(&paths, preset("Flat", starting_bands())).unwrap();
        let text = fs::read_to_string(paths.config_file.with_file_name("eq-presets.toml")).unwrap();
        let mut voice = starting_bands();
        voice[0] = Band {
            shape: Shape::Bell,
            frequency: 20_000.,
            gain_db: 24.,
            q: 1.,
            enabled: true,
        };
        assert_eq!(
            (
                read,
                ["Broken", "No bands"].map(|name| text.contains(name)),
                eq_presets(&paths).unwrap().len()
            ),
            (vec![preset("Voice", voice)], [true, true], 2)
        );
    }

    #[test]
    fn a_preset_without_a_name_or_with_one_too_long_is_refused() {
        let paths = scratch("eq-presets-names");
        let refused = ["  ", &"x".repeat(65)]
            .map(|name| save_eq_preset(&paths, preset(name, starting_bands())).is_err());
        assert_eq!(
            (refused, eq_presets(&paths).unwrap()),
            ([true, true], vec![])
        );
    }
}
