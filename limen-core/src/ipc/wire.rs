//! Versioned push messages and their bounded wire representation.

use serde::{Deserialize, Serialize};

use super::v1::VERSION;
use crate::audio::{Bands, Level, Spectrum};
use crate::daemon::snapshot::{ERROR_CAP, StateSnapshot, capped};
use crate::shortcut::status::ShortcutStatus;

/// A complete state update sent on one subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireSnapshot {
    /// Per-connection sequence, starting at one and increasing by one.
    pub seq: u64,
    /// Daemon-owned state without transport metadata.
    #[serde(flatten)]
    pub state: StateSnapshot,
    /// The current global-shortcut state with bounded variable fields.
    pub shortcut: ShortcutStatus,
}

impl WireSnapshot {
    pub(crate) fn new(seq: u64, state: StateSnapshot, mut shortcut: ShortcutStatus) -> Self {
        for trigger in [&mut shortcut.actual.toggle, &mut shortcut.actual.hold]
            .into_iter()
            .flatten()
        {
            trigger.description = capped(&trigger.description, 256).0;
            trigger.shortcuts.truncate(4);
        }
        shortcut.last_error = shortcut.last_error.map(|error| capped(&error, ERROR_CAP).0);
        Self {
            seq,
            state,
            shortcut,
        }
    }
}

/// One message on a subscription stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Push {
    /// A structured rejection, including an outdated daemon or capacity error.
    Error { message: String },
    /// Protocol and daemon identity sent once at connection start.
    Hello {
        protocol: u64,
        daemon_version: String,
    },
    /// A complete coalesced snapshot.
    Snapshot(Box<WireSnapshot>),
    /// A rate-limited recording level. A daemon from before the voice's
    /// bands were measured sends none.
    Level {
        rms: f32,
        dbfs: f32,
        #[serde(default)]
        bands: Bands,
    },
    /// What the equalizers of a running take hear, as it changes, to a
    /// subscriber that asked; none once the take is over.
    Spectra { eqs: Vec<Spectrum> },
}

impl Push {
    pub(crate) fn hello() -> Self {
        Self::Hello {
            protocol: VERSION,
            daemon_version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    pub(crate) fn level(level: Level) -> Self {
        Self::Level {
            rms: level.rms,
            dbfs: level.dbfs,
            bands: level.bands,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Push;
    use crate::audio::Spectrum;

    #[test]
    fn spectra_keep_their_shape_on_the_wire() {
        let spectra = Push::Spectra {
            eqs: vec![Spectrum {
                node: 2,
                db: vec![-96, -40, 0],
            }],
        };
        let line = serde_json::to_string(&spectra).unwrap();
        assert_eq!(
            (line.as_str(), serde_json::from_str::<Push>(&line).unwrap()),
            (
                r#"{"type":"spectra","eqs":[{"node":2,"db":[-96,-40,0]}]}"#,
                spectra
            )
        );
    }

    #[test]
    fn a_level_from_a_daemon_that_measures_no_bands_has_none() {
        let read = |line: &str| serde_json::from_str::<Push>(line).unwrap();
        assert_eq!(
            [
                read(r#"{"type":"level","rms":0.1,"dbfs":-20.0}"#),
                read(r#"{"type":"level","rms":0.1,"dbfs":-20.0,"bands":[0.5,0.25,0,0,1]}"#),
            ],
            [
                Push::Level {
                    rms: 0.1,
                    dbfs: -20.0,
                    bands: [0.; 5],
                },
                Push::Level {
                    rms: 0.1,
                    dbfs: -20.0,
                    bands: [0.5, 0.25, 0., 0., 1.],
                },
            ]
        );
    }
}
