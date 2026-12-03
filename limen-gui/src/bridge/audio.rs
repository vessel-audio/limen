//! The audio requests: the daemon's plugin library, the routing graph, and
//! the test recording; and the equalizer presets, files the bridge reads and
//! writes itself, as it does the config file.

use limen_core::{
    AudioGraphView, Paths, PluginLibrary, TestFiles, eq_presets, request, save_eq_preset, v1,
};
use parametric_eq::{Band, Preset};
use plugin_graph::{NodeId, Rack};
use tokio::sync::mpsc;

use super::lifecycle::is_outdated;
use super::tune::Tune;
use super::{BridgeEvent, Env};

/// What is asked of the plugin library. Only a scan, adding a bundle or
/// restoring what was removed reads any plugin; the rest read and write the
/// library file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryRequest {
    /// Read the library as saved.
    Get,
    /// Look for plugins in these folders from now on.
    Folders(Vec<String>),
    /// Read the folders and added bundles again.
    Scan,
    /// Add the plugin bundle at this path.
    Add(String),
    /// Take a plugin out of the library.
    Remove { path: String, class_id: String },
    /// Bring back the plugins that were taken out.
    Restore,
}

impl From<LibraryRequest> for v1::Request {
    fn from(request: LibraryRequest) -> Self {
        match request {
            LibraryRequest::Get => Self::AudioLibraryGet,
            LibraryRequest::Folders(folders) => Self::AudioLibraryFolders { folders },
            LibraryRequest::Scan => Self::AudioLibraryScan,
            LibraryRequest::Add(path) => Self::AudioLibraryAdd { path },
            LibraryRequest::Remove { path, class_id } => {
                Self::AudioLibraryRemove { path, class_id }
            }
            LibraryRequest::Restore => Self::AudioLibraryRestore,
        }
    }
}

/// What is asked of the equalizer presets.
#[derive(Debug, Clone, PartialEq)]
pub enum PresetRequest {
    /// Read the presets saved.
    List,
    /// Save a preset in place of any of its name.
    Save(Preset),
}

/// A request about audio; `id` comes back in the reply so an
/// older one cannot replace a newer one.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioRequest {
    /// Read the saved routing and the state of its plugins.
    Get { id: u64 },
    /// Save a routing, for the next take on, and for a take that is
    /// running as far as its equalizers go.
    Set { id: u64, rack: Rack },
    /// Retune the equalizer `node` of a take that is running, as its band is
    /// dragged; nothing is saved, and nothing comes back.
    Tune { node: NodeId, bands: Vec<Band> },
    /// Something about the plugin library.
    Library { id: u64, request: LibraryRequest },
    /// Show a plugin's own editor on the daemon's display.
    OpenEditor { node: NodeId },
    /// Record the microphone for `seconds`, processing it as it is recorded.
    Test { id: u64, seconds: u32 },
    /// Something about the equalizer presets.
    Presets { id: u64, request: PresetRequest },
}

/// Start `audio` off the bridge loop; its reply arrives on `events`.
pub(super) fn handle(env: &Env, events: &mpsc::Sender<BridgeEvent>, audio: AudioRequest) {
    let (paths, events, tuner) = (env.paths.clone(), events.clone(), env.tuner.clone());
    tokio::spawn(async move {
        let event = match audio {
            AudioRequest::Get { id } => Some(BridgeEvent::AudioGraph {
                id,
                result: graph(request(&paths, &v1::Request::AudioGraphGet).await),
            }),
            AudioRequest::Set { id, rack } => {
                // Nothing a drag sent before the save may undo it.
                let _hushed = tuner.hush().await;
                Some(BridgeEvent::AudioGraph {
                    id,
                    result: graph(request(&paths, &v1::Request::AudioGraphSet { rack }).await),
                })
            }
            AudioRequest::Tune { node, bands } => {
                tuner.tune(Tune { node, bands });
                None
            }
            AudioRequest::Library {
                id,
                request: wanted,
            } => Some(BridgeEvent::AudioLibrary {
                id,
                result: library(request(&paths, &wanted.into()).await),
            }),
            AudioRequest::OpenEditor { node } => Some(BridgeEvent::AudioEditor {
                result: ok(request(&paths, &v1::Request::AudioEditorOpen { node }).await),
            }),
            AudioRequest::Test { id, seconds } => Some(BridgeEvent::AudioTest {
                id,
                result: test(request(&paths, &v1::Request::AudioTest { seconds }).await),
            }),
            AudioRequest::Presets {
                id,
                request: wanted,
            } => Some(BridgeEvent::AudioPresets {
                id,
                result: presets(paths, wanted).await,
            }),
        };
        if let Some(event) = event {
            let _ = events.send(event).await;
        }
    });
}

/// The presets saved once `wanted` is done, read and written off the bridge
/// loop.
async fn presets(paths: Paths, wanted: PresetRequest) -> Result<Vec<Preset>, String> {
    tokio::task::spawn_blocking(move || match wanted {
        PresetRequest::List => eq_presets(&paths),
        PresetRequest::Save(preset) => save_eq_preset(&paths, preset),
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| format!("{error:#}"))
}

const UNEXPECTED: &str = "the daemon answered something else";

/// A daemon too old to know the request refuses it as invalid; the page says
/// the background service is outdated, as it does for the rest of the app.
fn refusal(message: String) -> String {
    match is_outdated(&message) {
        true => format!("{}: {message}", rust_i18n::t!("connection.outdated")),
        false => message,
    }
}

fn graph(reply: anyhow::Result<v1::Reply>) -> Result<AudioGraphView, String> {
    match reply.map_err(|error| format!("{error:#}"))? {
        v1::Reply::AudioGraph(view) => Ok(view),
        v1::Reply::Error { message } => Err(refusal(message)),
        other => Err(format!("{UNEXPECTED}: {other:?}")),
    }
}

fn library(reply: anyhow::Result<v1::Reply>) -> Result<PluginLibrary, String> {
    match reply.map_err(|error| format!("{error:#}"))? {
        v1::Reply::AudioLibrary(library) => Ok(library),
        v1::Reply::Error { message } => Err(refusal(message)),
        other => Err(format!("{UNEXPECTED}: {other:?}")),
    }
}

fn ok(reply: anyhow::Result<v1::Reply>) -> Result<(), String> {
    match reply.map_err(|error| format!("{error:#}"))? {
        v1::Reply::Ok => Ok(()),
        v1::Reply::Error { message } => Err(refusal(message)),
        other => Err(format!("{UNEXPECTED}: {other:?}")),
    }
}

fn test(reply: anyhow::Result<v1::Reply>) -> Result<TestFiles, String> {
    match reply.map_err(|error| format!("{error:#}"))? {
        v1::Reply::AudioTest(files) => Ok(files),
        v1::Reply::Error { message } => Err(refusal(message)),
        other => Err(format!("{UNEXPECTED}: {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use limen_core::Paths;
    use parametric_eq::{Preset, starting_bands};

    use super::{PresetRequest, presets};

    #[tokio::test]
    async fn a_preset_saved_through_the_bridge_is_listed_and_a_nameless_one_is_refused() {
        let root =
            std::env::temp_dir().join(format!("limen-bridge-presets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let paths = Paths {
            config_file: root.join("config.toml"),
            socket: root.join("limen.sock"),
            log_file: root.join("daemon.log"),
            cache_dir: root.join("cache"),
        };
        let warm = Preset {
            name: "Warm".to_string(),
            bands: starting_bands(),
        };
        let saved = presets(paths.clone(), PresetRequest::Save(warm.clone())).await;
        let nameless = presets(
            paths.clone(),
            PresetRequest::Save(Preset {
                name: String::new(),
                ..warm.clone()
            }),
        )
        .await;
        let listed = presets(paths, PresetRequest::List).await;
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(
            (saved, nameless.is_err(), listed),
            (Ok(vec![warm.clone()]), true, Ok(vec![warm]))
        );
    }
}
