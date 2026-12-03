//! Previews: the routing page, light and dark, and the title bar's mark while
//! a take is recorded, screenshotted for a look at them rather than a check
//! on what they do. They wait only for what they
//! show to settle, and keep their screenshots with the case's artifacts.
//! `cargo gui-preview` runs them; `cargo gui-e2e`, and so CI, leaves them out.

use std::time::Duration;

use anyhow::{Context, Result};
use limen_core::Spectrum;
use parametric_eq::starting_bands;
use plugin_graph::{Branch, PluginRef, Rack, Sidechain, Step};

use super::settings::dark;
use crate::daemon::Scenario;
use crate::desktop::{Key, SystemScheme};
use crate::session::{APP_ID, Daemon, Launch, Session};

/// The Audio routing page in the desktop's light scheme.
pub fn the_routing_page_in_light() -> Result<()> {
    routing(SystemScheme::Unset)
}

/// The Audio routing page in the desktop's dark scheme.
pub fn the_routing_page_in_dark() -> Result<()> {
    routing(SystemScheme::PreferDark)
}

/// The title bar's mark while a take is recorded, its bars at the bands the
/// fake daemon measures, and once the take ends, back in the mark's shape.
pub fn the_mark_while_recording() -> Result<()> {
    let session = Session::fake(Scenario::default())?;
    session.click("dictation-primary")?;
    session.named("dictation-status", "Recording")?;
    // The bars settle in well under a second, out of sight of AT-SPI.
    std::thread::sleep(Duration::from_secs(1));
    session.screenshot("recording")?;
    session.click("dictation-primary")?;
    session.named("dictation-status", "Idle")?;
    std::thread::sleep(Duration::from_secs(1));
    session.screenshot("stopped")
}

/// A plugin keyed by the microphone, a gain renamed, a parallel group with a
/// plugin and an equalizer switched off, a plugin switched off whose name is
/// too long for its card, and an equalizer renamed, its bands raised and cut.
fn gallery() -> Rack {
    let plugin = |name: &str| PluginRef {
        path: format!("/plugins/{name}.vst3"),
        class_id: "00".to_string(),
        name: name.to_string(),
        enabled: true,
        sidechain: Sidechain::Off,
    };
    let mut shaped = starting_bands();
    shaped[0].gain_db = 4.;
    shaped[2].gain_db = -3.;
    Rack {
        steps: vec![
            Step::Plugin {
                id: 2,
                plugin: PluginRef {
                    sidechain: Sidechain::On,
                    ..plugin("Compressor")
                },
            },
            Step::Gain {
                id: 3,
                name: Some("Trim".to_string()),
                enabled: true,
                db: -3.,
            },
            Step::Parallel {
                id: 4,
                branches: vec![
                    Branch::of(vec![Step::Plugin {
                        id: 5,
                        plugin: plugin("Reverb"),
                    }]),
                    Branch::of(vec![Step::Eq {
                        id: 6,
                        name: None,
                        enabled: false,
                        bands: starting_bands(),
                    }]),
                ],
            },
            Step::Plugin {
                id: 7,
                plugin: PluginRef {
                    enabled: false,
                    ..plugin("Multiband compressor with a long name")
                },
            },
            Step::Eq {
                id: 8,
                name: Some("Air".to_string()),
                enabled: true,
                bands: shaped,
            },
        ],
    }
}

/// What a voice sounds like to the equalizer `node`, as a take would measure
/// it: loudest about 250 Hz, falling away more steeply below than above, with
/// a little unevenness, as a voice has.
fn voice(node: u32) -> Spectrum {
    let db = (0..96)
        .map(|band| {
            let frequency = 20. * 1_000f32.powf((band as f32 + 0.5) / 96.);
            let below = (150. / frequency).log2().max(0.);
            let above = (frequency / 400.).log2().max(0.);
            let uneven = (band as f32 * 1.7).sin() * 3.;
            (-30. - 18. * below - 7. * above + uneven).clamp(-96., 0.) as i8
        })
        .collect();
    Spectrum { node, db }
}

/// The routing page in `scheme`, on the gallery: its start and its end, the
/// last equalizer renamed by a double click on its name, and the panels of
/// both equalizers, side by side, the last opened in front, each over what it
/// hears of a voice.
fn routing(scheme: SystemScheme) -> Result<()> {
    let painted_dark = match scheme {
        SystemScheme::Unset => false,
        SystemScheme::PreferDark => true,
    };
    let session = Session::launch(Launch {
        daemon: Daemon::Fake(Box::new(Scenario {
            rack: Some(gallery()),
            spectra: vec![voice(6), voice(8)],
            ..Scenario::default()
        })),
        scheme,
        ..Launch::default()
    })?;
    // The whole screen, so as much of the rack as fits shows.
    session.x11().resize(APP_ID, 1280, 800)?;
    session.click("routing-page")?;
    session.until("the desktop's scheme", || {
        Ok(dark(&session)? == painted_dark)
    })?;
    session.settled("step-2")?;
    session.screenshot("start")?;
    session.reveal("step-8")?;
    session.screenshot("end")?;
    let name = session
        .settled("name-8")?
        .bounds
        .context("the name is off screen")?;
    session.double_click(name.center())?;
    session.settled("rename-8")?;
    session.screenshot("renaming")?;
    session.chord(&[Key::RETURN])?;
    session.click("edit-here-6")?;
    session.settled("eq-6-panel")?;
    session.click("edit-here-8")?;
    session.settled("eq-8-panel")?;
    session.screenshot("panels")
}
