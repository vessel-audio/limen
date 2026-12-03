use std::sync::Arc;
use std::time::Duration;

use limen_core::{
    BoxFuture, ChatModel, Connection, ModelBackend, Proxy, SignInPrompt, Subscription, Transcriber,
};

use super::{Backoff, is_outdated};

/// A model backend for bridge tests, which never reach a model.
struct NoModels;

impl ModelBackend for NoModels {
    fn transcriber(&self, _: Connection, _: String) -> anyhow::Result<Box<dyn Transcriber>> {
        anyhow::bail!("bridge tests transcribe nothing")
    }

    fn chat(&self, _: Connection, _: String) -> anyhow::Result<Box<dyn ChatModel>> {
        anyhow::bail!("bridge tests polish nothing")
    }

    fn models(&self, _: Connection) -> BoxFuture<'_, anyhow::Result<Vec<String>>> {
        Box::pin(async { anyhow::bail!("bridge tests list no models") })
    }

    fn sign_in(
        &self,
        _: Subscription,
        _: Proxy,
        _: SignInPrompt,
    ) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async { anyhow::bail!("bridge tests sign in to nothing") })
    }

    fn sign_out(&self, _: Subscription, _: Proxy) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async { Ok(()) })
    }

    fn signed_in(&self, _: Subscription) -> bool {
        false
    }
}

#[test]
fn reconnect_backoff_doubles_to_a_cap_and_resets_after_hello() {
    let mut backoff = Backoff::default();
    let intervals = std::iter::from_fn(|| Some(backoff.next()))
        .take(5)
        .collect::<Vec<_>>();
    assert_eq!(
        intervals,
        [
            Duration::from_millis(500),
            Duration::from_secs(1),
            Duration::from_secs(2),
            Duration::from_secs(4),
            Duration::from_secs(5),
        ]
    );
    assert_eq!(backoff.next(), Duration::from_secs(5));
    backoff = Backoff::default();
    assert_eq!(backoff.next(), Duration::from_millis(500));
}

#[test]
fn outdated_errors_are_limited_to_protocol_rejections() {
    assert!(is_outdated("invalid request: unknown variant `subscribe`"));
    assert!(is_outdated("unknown variant `toggle`"));
    assert!(!is_outdated("too many subscribers"));
    assert!(!is_outdated("not recording"));
}

#[tokio::test]
async fn a_refused_save_drops_what_a_drag_retuned_while_it_was_out() {
    use limen_core::{Paths, v1};
    use plugin_graph::Rack;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    use super::{AudioRequest, BridgeEvent, Env};

    let root = std::env::temp_dir().join(format!("limen-bridge-refused-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let paths = Paths {
        config_file: root.join("config.toml"),
        socket: root.join("limen.sock"),
        log_file: root.join("daemon.log"),
        cache_dir: root.join("cache"),
    };
    let listener = tokio::net::UnixListener::bind(&paths.socket).unwrap();
    let (saving, saved) = tokio::sync::oneshot::channel();
    let (refuse, refusing) = tokio::sync::oneshot::channel::<()>();
    // A daemon that refuses the save once told to, then hears what comes
    // after it for a while.
    let server = tokio::spawn(async move {
        let read = async |listener: &tokio::net::UnixListener| {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            (serde_json::from_str::<v1::Request>(&line).unwrap(), stream)
        };
        let (first, mut stream) = read(&listener).await;
        saving.send(()).unwrap();
        refusing.await.unwrap();
        stream
            .write_all(b"{\"type\":\"error\",\"message\":\"refused\"}\n")
            .await
            .unwrap();
        let mut after = Vec::new();
        while let Ok((request, mut stream)) =
            tokio::time::timeout(Duration::from_millis(200), read(&listener)).await
        {
            after.push(request);
            stream.write_all(b"{\"type\":\"ok\"}\n").await.unwrap();
        }
        (first, after)
    });
    let (tuner, retunes, following) = super::tune::Tuner::new(paths.clone());
    let following = tokio::spawn(following);
    let env = Env {
        paths,
        models: Arc::new(NoModels),
        host: limen_core::DaemonHost::Detached,
        signing: Default::default(),
        tuner,
    };
    let (events, mut event_rx) = tokio::sync::mpsc::channel(8);
    super::audio::handle(
        &env,
        &events,
        AudioRequest::Set {
            id: 1,
            rack: Rack::default(),
        },
    );
    saved.await.unwrap();
    // Dragged while the save is out, then dropped with it.
    retunes.tune(2, Vec::new());
    refuse.send(()).unwrap();
    let reply = match event_rx.recv().await {
        Some(BridgeEvent::AudioGraph { id, result }) => Some((id, result.err())),
        _ => None,
    };
    let (first, after) = server.await.unwrap();
    following.abort();
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(
        (first, reply, after),
        (
            v1::Request::AudioGraphSet {
                rack: Rack::default()
            },
            Some((1, Some("refused".to_string()))),
            Vec::new()
        )
    );
}

#[tokio::test]
async fn shutdown_waits_for_socket_cleanup_before_reporting_stopped() {
    use std::fs;

    use limen_core::Paths;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    use super::{BridgeCommand, Env, SpawnGate, handle_command};

    let root = std::env::temp_dir().join(format!("limen-bridge-shutdown-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let paths = Paths {
        config_file: root.join("config.toml"),
        socket: root.join("limen.sock"),
        log_file: root.join("daemon.log"),
        cache_dir: root.join("cache"),
    };
    let listener = tokio::net::UnixListener::bind(&paths.socket).unwrap();
    let socket = paths.socket.clone();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = String::new();
        BufReader::new(&mut stream)
            .read_line(&mut request)
            .await
            .unwrap();
        assert!(request.contains("shutdown"));
        stream.write_all(b"{\"type\":\"ok\"}\n").await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(stream);
        drop(listener);
        tokio::time::sleep(Duration::from_millis(50)).await;
        fs::remove_file(socket).unwrap();
    });
    let (events, mut event_rx) = tokio::sync::mpsc::channel(8);
    let mut stream = None;
    let mut spawn = SpawnGate { task: None };
    let mut stopped = false;
    let mut shortcuts = tokio::task::JoinSet::new();

    let env = Env {
        paths: paths.clone(),
        models: Arc::new(NoModels),
        host: limen_core::DaemonHost::Detached,
        signing: Default::default(),
        tuner: super::tune::Tuner::new(paths.clone()).0,
    };
    handle_command(
        &env,
        &events,
        BridgeCommand::ShutdownDaemon,
        &mut stream,
        &mut spawn,
        &mut stopped,
        &mut shortcuts,
    )
    .await;

    assert!(
        !paths.socket.exists(),
        "shutdown was reported before socket cleanup"
    );
    assert!(stopped);
    assert!(matches!(
        event_rx.recv().await,
        Some(super::BridgeEvent::Msg(crate::model::Msg::DaemonStopped))
    ));
    server.await.unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn termination_removes_a_stale_socket_after_process_exit() {
    use limen_core::Paths;
    use std::fs;

    let root = std::env::temp_dir().join(format!("limen-bridge-terminate-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let paths = Paths {
        config_file: root.join("config.toml"),
        socket: root.join("limen.sock"),
        log_file: root.join("daemon.log"),
        cache_dir: root.join("cache"),
    };
    drop(tokio::net::UnixListener::bind(&paths.socket).unwrap());
    let socket = limen_core::SocketIdentity::for_path(&paths).unwrap();
    let mut child = std::process::Command::new("sh")
        .args(["-c", "sleep 0.05"])
        .spawn()
        .unwrap();

    super::wait_for_termination(
        &paths,
        limen_core::DaemonTermination {
            pid: child.id(),
            socket,
        },
    )
    .await
    .unwrap();

    child.wait().unwrap();
    assert!(!paths.socket.exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn what_the_equalizers_hear_is_asked_for_and_reaches_the_window() {
    use limen_core::{Paths, Spectrum};
    use std::io::{BufRead, Write};

    let root = std::env::temp_dir().join(format!("limen-bridge-spectra-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let paths = Paths {
        config_file: root.join("config.toml"),
        socket: root.join("limen.sock"),
        log_file: root.join("daemon.log"),
        cache_dir: root.join("cache"),
    };
    let listener = std::os::unix::net::UnixListener::bind(&paths.socket).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = String::new();
        std::io::BufReader::new(&mut stream)
            .read_line(&mut request)
            .unwrap();
        stream
            .write_all(b"{\"type\":\"hello\",\"protocol\":1,\"daemon_version\":\"test\"}\n")
            .unwrap();
        stream
            .write_all(b"{\"type\":\"spectra\",\"eqs\":[{\"node\":2,\"db\":[-96,-40,0]}]}\n")
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
        request
    });
    let (_commands, _retunes, mut events, bridge) =
        super::start(paths, Arc::new(NoModels), limen_core::DaemonHost::Detached);
    let spectra = std::iter::from_fn(|| events.blocking_recv()).find_map(|event| match event {
        super::BridgeEvent::Msg(crate::model::Msg::Spectra(spectra)) => Some(spectra),
        _ => None,
    });

    bridge.stop();
    let request = server.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(
        (request.as_str(), spectra),
        (
            "{\"v\":1,\"type\":\"subscribe\",\"analysis\":\"on\"}\n",
            Some(vec![Spectrum {
                node: 2,
                db: vec![-96, -40, 0],
            }])
        )
    );
}

#[test]
fn a_level_reaches_the_window_with_the_voice_s_bands() {
    use limen_core::{Level, Paths};
    use std::io::{BufRead, Write};

    let root = std::env::temp_dir().join(format!("limen-bridge-level-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let paths = Paths {
        config_file: root.join("config.toml"),
        socket: root.join("limen.sock"),
        log_file: root.join("daemon.log"),
        cache_dir: root.join("cache"),
    };
    let listener = std::os::unix::net::UnixListener::bind(&paths.socket).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = String::new();
        std::io::BufReader::new(&mut stream)
            .read_line(&mut request)
            .unwrap();
        stream
            .write_all(b"{\"type\":\"hello\",\"protocol\":1,\"daemon_version\":\"test\"}\n")
            .unwrap();
        stream
            .write_all(
                b"{\"type\":\"level\",\"rms\":0.1,\"dbfs\":-20.0,\"bands\":[0.5,0.25,0,0,1]}\n",
            )
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
    });
    let (_commands, _retunes, mut events, bridge) =
        super::start(paths, Arc::new(NoModels), limen_core::DaemonHost::Detached);
    let level = std::iter::from_fn(|| events.blocking_recv()).find_map(|event| match event {
        super::BridgeEvent::Msg(crate::model::Msg::Level(level)) => Some(level),
        _ => None,
    });

    bridge.stop();
    server.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(
        level,
        Some(Level {
            rms: 0.1,
            dbfs: -20.0,
            bands: [0.5, 0.25, 0., 0., 1.],
        })
    );
}

#[test]
fn stop_ends_the_bridge_while_another_sender_is_alive() {
    use limen_core::Paths;
    use std::io::{BufRead, Write};

    let root = std::env::temp_dir().join(format!("limen-bridge-quit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let paths = Paths {
        config_file: root.join("config.toml"),
        socket: root.join("limen.sock"),
        log_file: root.join("daemon.log"),
        cache_dir: root.join("cache"),
    };
    let listener = std::os::unix::net::UnixListener::bind(&paths.socket).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = String::new();
        std::io::BufReader::new(&mut stream)
            .read_line(&mut request)
            .unwrap();
        assert!(request.contains("subscribe"));
        stream
            .write_all(b"{\"type\":\"hello\",\"protocol\":1,\"daemon_version\":\"test\"}\n")
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
    });
    let (commands, _retunes, mut events, bridge) =
        super::start(paths, Arc::new(NoModels), limen_core::DaemonHost::Detached);
    let retained = commands.clone();
    assert!(matches!(
        events.blocking_recv(),
        Some(super::BridgeEvent::Msg(crate::model::Msg::Hello { .. }))
    ));

    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        bridge.stop();
        let _ = done.send(());
    });
    assert!(
        finished.recv_timeout(Duration::from_secs(1)).is_ok(),
        "bridge stayed alive after stop"
    );
    drop(retained);
    server.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn termination_does_not_remove_a_replacement_socket() {
    use limen_core::Paths;
    use std::fs;

    let root = std::env::temp_dir().join(format!(
        "limen-bridge-terminate-owner-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let paths = Paths {
        config_file: root.join("config.toml"),
        socket: root.join("limen.sock"),
        log_file: root.join("daemon.log"),
        cache_dir: root.join("cache"),
    };
    drop(tokio::net::UnixListener::bind(&paths.socket).unwrap());
    let socket = limen_core::SocketIdentity::for_path(&paths).unwrap();
    fs::remove_file(&paths.socket).unwrap();
    let _replacement = tokio::net::UnixListener::bind(&paths.socket).unwrap();
    let mut child = std::process::Command::new("sh")
        .args(["-c", "sleep 0.05"])
        .spawn()
        .unwrap();

    super::wait_for_termination(
        &paths,
        limen_core::DaemonTermination {
            pid: child.id(),
            socket,
        },
    )
    .await
    .unwrap();

    child.wait().unwrap();
    assert!(paths.socket.exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn hello_protocol_mismatch_offers_termination_without_keeping_the_stream() {
    use limen_core::Paths;
    use std::io::{BufRead, Write};

    let root = std::env::temp_dir().join(format!("limen-bridge-protocol-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let paths = Paths {
        config_file: root.join("config.toml"),
        socket: root.join("limen.sock"),
        log_file: root.join("daemon.log"),
        cache_dir: root.join("cache"),
    };
    let listener = std::os::unix::net::UnixListener::bind(&paths.socket).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = String::new();
        std::io::BufReader::new(&mut stream)
            .read_line(&mut request)
            .unwrap();
        assert!(request.contains("subscribe"));
        stream
            .write_all(b"{\"type\":\"hello\",\"protocol\":2,\"daemon_version\":\"future\"}\n")
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
    });
    let (_commands, _retunes, mut events, bridge) =
        super::start(paths, Arc::new(NoModels), limen_core::DaemonHost::Detached);
    let first = events.blocking_recv();
    bridge.stop();
    server.join().unwrap();

    assert!(matches!(
        first,
        Some(super::BridgeEvent::Msg(crate::model::Msg::DaemonError { message }))
            if message.contains("protocol 2")
    ));
    assert!(matches!(
        events.blocking_recv(),
        Some(super::BridgeEvent::OfferTerminate)
    ));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test(start_paused = true)]
async fn shutdown_waits_for_the_full_cleanup_budget() {
    use limen_core::Paths;
    use std::fs;

    let root = std::env::temp_dir().join(format!(
        "limen-bridge-shutdown-budget-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let paths = Paths {
        config_file: root.join("config.toml"),
        socket: root.join("limen.sock"),
        log_file: root.join("daemon.log"),
        cache_dir: root.join("cache"),
    };
    drop(tokio::net::UnixListener::bind(&paths.socket).unwrap());
    let socket = paths.socket.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(6)).await;
        fs::remove_file(socket).unwrap();
    });

    super::wait_for_socket_removal(&paths).await.unwrap();

    assert!(!paths.socket.exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn stop_returns_while_the_event_queue_is_full() {
    use limen_core::Paths;
    use std::io::{BufRead, Read, Write};

    let root = std::env::temp_dir().join(format!("limen-bridge-full-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let paths = Paths {
        config_file: root.join("config.toml"),
        socket: root.join("limen.sock"),
        log_file: root.join("daemon.log"),
        cache_dir: root.join("cache"),
    };
    let listener = std::os::unix::net::UnixListener::bind(&paths.socket).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = String::new();
        std::io::BufReader::new(&mut stream)
            .read_line(&mut request)
            .unwrap();
        stream
            .write_all(b"{\"type\":\"hello\",\"protocol\":1,\"daemon_version\":\"test\"}\n")
            .unwrap();
        // More pushes than the event queue holds, so the bridge blocks on it.
        for _ in 0..200 {
            stream
                .write_all(b"{\"type\":\"level\",\"rms\":0.1,\"dbfs\":-20.0}\n")
                .unwrap();
        }
        // Hold the connection until the bridge drops it.
        let _ = stream.read(&mut [0; 1]);
    });
    let (_commands, _retunes, _events, bridge) =
        super::start(paths, Arc::new(NoModels), limen_core::DaemonHost::Detached);
    std::thread::sleep(Duration::from_millis(200));

    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        bridge.stop();
        let _ = done.send(());
    });
    assert!(
        finished.recv_timeout(Duration::from_secs(1)).is_ok(),
        "bridge blocked on the full event queue ignored stop"
    );
    server.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
