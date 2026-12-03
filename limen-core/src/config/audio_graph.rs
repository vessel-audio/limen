//! Where the audio routing and its plugins' state are kept: beside the
//! config file rather than in it, so the GUI can edit them even when a tool
//! such as home-manager owns `config.toml`.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use plugin_graph::{GraphSpec, NodeId, Rack};

use super::Paths;

impl Paths {
    /// The routing, as TOML.
    pub(crate) fn audio_graph_file(&self) -> PathBuf {
        self.config_file.with_file_name("audio-graph.toml")
    }

    /// The saved state of the plugin at node `node` of the routing.
    pub(crate) fn plugin_state_file(&self, node: NodeId) -> PathBuf {
        self.config_file
            .with_file_name("audio-plugins")
            .join(format!("{node}.state"))
    }
}

/// The routing a file holds: a rack, or a free graph from before racks,
/// which converts when it is a plain chain.
fn parse_rack(text: &str, file: &Path) -> Result<Rack> {
    let unparsed = || format!("failed to parse {}", file.display());
    let table: toml::Table = toml::from_str(text).with_context(unparsed)?;
    let rack = match table.contains_key("nodes") {
        true => {
            let graph: GraphSpec = toml::from_str(text).with_context(unparsed)?;
            super::legacy_graph::rack_of(&graph).with_context(|| {
                format!(
                    "{} holds routing from an older version that cannot be shown as \
                     series and parallel steps; reset the routing to start again",
                    file.display()
                )
            })?
        }
        false => toml::from_str(text).with_context(unparsed)?,
    };
    rack.validate()
        .with_context(|| format!("{} cannot be used", file.display()))?;
    Ok(rack)
}

/// The saved routing; an empty one, which changes nothing, when none is
/// saved.
pub(crate) fn load_rack(paths: &Paths) -> Result<Rack> {
    let file = paths.audio_graph_file();
    match fs::read_to_string(&file) {
        Ok(text) => parse_rack(&text, &file),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Rack::default()),
        Err(error) => Err(error).with_context(|| format!("failed to read {}", file.display())),
    }
}

/// Save the routing. A file there that cannot be read is kept beside it as
/// `audio-graph.old.toml` rather than lost.
pub(crate) fn save_rack(paths: &Paths, rack: &Rack) -> Result<()> {
    let text = toml::to_string_pretty(rack).context("failed to write the audio routing")?;
    let _lock = super::lock_dir(&paths.config_file)?;
    let file = paths.audio_graph_file();
    if file.exists() && load_rack(paths).is_err() {
        let kept = file.with_file_name("audio-graph.old.toml");
        fs::copy(&file, &kept)
            .with_context(|| format!("failed to keep the old routing as {}", kept.display()))?;
    }
    write_atomically(&file, text.as_bytes())
}

/// The saved state of the plugin `identity` names at `node`. State saved for
/// another plugin under the same node id is not this plugin's, and is
/// ignored.
pub(crate) fn load_plugin_state(
    paths: &Paths,
    node: NodeId,
    identity: &str,
) -> Result<Option<Vec<u8>>> {
    let file = paths.plugin_state_file(node);
    match fs::read(&file) {
        Ok(saved) => Ok(saved
            .strip_prefix(identity.as_bytes())
            .and_then(|rest| rest.strip_prefix(&[0]))
            .map(<[u8]>::to_vec)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("failed to read {}", file.display())),
    }
}

/// Save the state of the plugin `identity` names at `node`; the identity is
/// kept with it so that it is only restored into the same plugin.
pub(crate) fn save_plugin_state(
    paths: &Paths,
    node: NodeId,
    identity: &str,
    state: &[u8],
) -> Result<()> {
    let _lock = super::lock_dir(&paths.config_file)?;
    let saved = [identity.as_bytes(), &[0], state].concat();
    write_atomically(&paths.plugin_state_file(node), &saved)
}

/// Forget a plugin's saved state, as when its node is gone or holds another
/// plugin now.
pub(crate) fn delete_plugin_state(paths: &Paths, node: NodeId) -> Result<()> {
    let _lock = super::lock_dir(&paths.config_file)?;
    match fs::remove_file(paths.plugin_state_file(node)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context("failed to remove a plugin's saved state"),
    }
}

/// Write `contents` to a temp file beside `file` and rename it into place, so
/// a reader sees the old contents or the new, never a part.
pub(super) fn write_atomically(file: &Path, contents: &[u8]) -> Result<()> {
    let dir = file.parent().context("path has no parent directory")?;
    fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let temp = file.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&temp, contents).with_context(|| format!("failed to write {}", temp.display()))?;
    fs::rename(&temp, file).with_context(|| format!("failed to replace {}", file.display()))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use plugin_graph::{Branch, Rack, Step};

    use super::{load_plugin_state, load_rack, save_plugin_state, save_rack};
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

    #[test]
    fn a_rack_and_a_plugins_state_are_saved_beside_the_config() {
        let paths = scratch("audio-graph");
        let before = (
            load_rack(&paths).unwrap(),
            load_plugin_state(&paths, 2, "a").unwrap(),
        );
        let rack = Rack {
            steps: vec![Step::Parallel {
                id: 3,
                branches: vec![
                    Branch::of(vec![Step::Gain {
                        id: 2,
                        name: None,
                        enabled: true,
                        db: -6.,
                    }]),
                    Branch::of(Vec::new()),
                ],
            }],
        };
        save_rack(&paths, &rack).unwrap();
        save_plugin_state(&paths, 2, "a", &[0, 255, 7]).unwrap();
        assert_eq!(
            (
                before,
                load_rack(&paths).unwrap(),
                load_plugin_state(&paths, 2, "a").unwrap(),
            ),
            ((Rack::default(), None), rack, Some(vec![0, 255, 7]))
        );
    }

    #[test]
    fn an_old_chain_loads_as_a_rack_and_an_old_graph_that_is_not_one_is_kept_when_replaced() {
        let paths = scratch("audio-graph-old");
        let chain = "[[nodes]]\nid = 0\ntype = \"input\"\n[[nodes]]\nid = 1\ntype = \"output\"\n\
                     [[nodes]]\nid = 2\ntype = \"gain\"\ndb = -6.0\n\
                     [[edges]]\nfrom = { node = 0, port = 0 }\nto = { node = 2, port = 0 }\n\
                     [[edges]]\nfrom = { node = 2, port = 0 }\nto = { node = 1, port = 0 }\n";
        fs::write(paths.audio_graph_file(), chain).unwrap();
        let converted = load_rack(&paths).unwrap();
        // The input wired to nothing: not a chain.
        let unwired = "[[nodes]]\nid = 0\ntype = \"input\"\n[[nodes]]\nid = 1\ntype = \"output\"\n";
        fs::write(paths.audio_graph_file(), unwired).unwrap();
        let refused = load_rack(&paths).is_err();
        save_rack(&paths, &Rack::default()).unwrap();
        assert_eq!(
            (
                converted,
                refused,
                load_rack(&paths).unwrap(),
                fs::read_to_string(
                    paths
                        .audio_graph_file()
                        .with_file_name("audio-graph.old.toml")
                )
                .unwrap(),
            ),
            (
                Rack {
                    steps: vec![Step::Gain {
                        id: 2,
                        name: None,
                        enabled: true,
                        db: -6.,
                    }]
                },
                true,
                Rack::default(),
                unwired.to_string(),
            )
        );
    }

    #[test]
    fn state_saved_for_one_plugin_is_not_restored_into_another() {
        let paths = scratch("audio-state-identity");
        save_plugin_state(&paths, 2, "a.vst3\n00", &[1, 2]).unwrap();
        assert_eq!(
            (
                load_plugin_state(&paths, 2, "a.vst3\n00").unwrap(),
                load_plugin_state(&paths, 2, "b.vst3\n00").unwrap(),
                load_plugin_state(&paths, 2, "a.vst3").unwrap(),
            ),
            (Some(vec![1, 2]), None, None)
        );
    }

    #[test]
    fn a_routing_that_does_not_parse_is_an_error_not_the_default() {
        let paths = scratch("audio-graph-bad");
        fs::write(paths.audio_graph_file(), "steps = 3").unwrap();
        assert!(load_rack(&paths).is_err());
    }
}
