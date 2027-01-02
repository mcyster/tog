use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::{NgrokError, NgrokTunnel, NgrokTunnelOptions};

fn fake_executable(script: &str, directory: &tempfile::TempDir) -> PathBuf {
    let path = directory.path().join("fake-ngrok");
    std::fs::write(&path, script).expect("the fake executable should be written");
    let mut permissions = std::fs::metadata(&path)
        .expect("the fake executable should exist")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions).expect("the fake executable should be executable");
    path
}

async fn agent_api(tunnels: Value) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let app = Router::new().route("/api/tunnels", get(move || async move { Json(tunnels) }));
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("the agent API should bind");
    let address = listener
        .local_addr()
        .expect("the agent API address should resolve");
    let server = tokio::spawn(async move {
        axum::serve(listener, app)
            .await
            .expect("the agent API should serve");
    });
    (address, server)
}

fn options(
    executable: PathBuf,
    port: u16,
    agent_api_url: String,
    startup_timeout: Duration,
) -> NgrokTunnelOptions {
    NgrokTunnelOptions {
        executable,
        port,
        agent_api_url,
        startup_timeout,
    }
}

fn fake_tunnel(public_url: &str, addr: &str) -> Value {
    json!({
        "name": "command_line",
        "public_url": public_url,
        "proto": "https",
        "config": { "addr": addr }
    })
}

#[tokio::test]
async fn discovers_the_public_url_of_its_own_tunnel() {
    let directory = tempfile::tempdir().expect("a temporary directory should be created");
    let fake = fake_executable("#!/bin/sh\nexec sleep 60\n", &directory);
    let (address, _server) = agent_api(json!({
        "tunnels": [fake_tunnel("https://d95211d2.ngrok.app", "127.0.0.1:8472")]
    }))
    .await;
    let tunnel = NgrokTunnel::start(options(
        fake,
        8472,
        format!("http://{address}"),
        Duration::from_secs(5),
    ))
    .await
    .expect("the tunnel should be discovered");
    assert_eq!(tunnel.public_url(), "https://d95211d2.ngrok.app");
    tunnel.shutdown().await;
}

#[tokio::test]
async fn accepts_a_localhost_forwarding_address() {
    let directory = tempfile::tempdir().expect("a temporary directory should be created");
    let fake = fake_executable("#!/bin/sh\nexec sleep 60\n", &directory);
    let (address, _server) = agent_api(json!({
        "tunnels": [fake_tunnel("https://localhost.ngrok.app", "localhost:8472")]
    }))
    .await;
    let tunnel = NgrokTunnel::start(options(
        fake,
        8472,
        format!("http://{address}"),
        Duration::from_secs(5),
    ))
    .await
    .expect("the tunnel should be discovered");
    assert_eq!(tunnel.public_url(), "https://localhost.ngrok.app");
    tunnel.shutdown().await;
}

#[tokio::test]
async fn ignores_unrelated_tunnels_and_times_out() {
    let directory = tempfile::tempdir().expect("a temporary directory should be created");
    let fake = fake_executable("#!/bin/sh\nexec sleep 60\n", &directory);
    let (address, _server) = agent_api(json!({
        "tunnels": [fake_tunnel("https://other.ngrok.app", "127.0.0.1:9999")]
    }))
    .await;
    let error = NgrokTunnel::start(options(
        fake,
        8472,
        format!("http://{address}"),
        Duration::from_millis(400),
    ))
    .await
    .expect_err("an unrelated tunnel should not satisfy discovery");
    assert!(matches!(error, NgrokError::TunnelNotReady { .. }));
}

#[tokio::test]
async fn reports_an_actionable_error_when_ngrok_exits_during_startup() {
    let directory = tempfile::tempdir().expect("a temporary directory should be created");
    let fake = fake_executable(
        "#!/bin/sh\necho 'authentication failed' >&2\nexit 1\n",
        &directory,
    );
    let (address, _server) = agent_api(json!({ "tunnels": [] })).await;
    let error = NgrokTunnel::start(options(
        fake,
        8472,
        format!("http://{address}"),
        Duration::from_secs(5),
    ))
    .await
    .expect_err("an exiting child should fail startup");
    let message = error.to_string();
    assert!(
        message.contains("authentication failed"),
        "the error should include the ngrok output: {message}"
    );
    assert!(matches!(error, NgrokError::ChildExited { .. }));
}

#[tokio::test]
async fn reports_a_clear_error_when_ngrok_cannot_be_started() {
    let missing = PathBuf::from("/nonexistent/ngrok-binary");
    let error = NgrokTunnel::start(options(
        missing,
        8472,
        "http://127.0.0.1:4040".to_owned(),
        Duration::from_secs(1),
    ))
    .await
    .expect_err("a missing executable should fail");
    assert!(matches!(error, NgrokError::SpawnFailed(_)));
    assert!(error.to_string().contains("could not start ngrok"));
}

#[tokio::test]
async fn shutdown_terminates_and_reaps_the_child_process() {
    let directory = tempfile::tempdir().expect("a temporary directory should be created");
    let fake = fake_executable(
        "#!/bin/sh\necho $$ > \"$0.pid\"\nexec sleep 60\n",
        &directory,
    );
    let (address, _server) = agent_api(json!({
        "tunnels": [fake_tunnel("https://fake.ngrok.app", "127.0.0.1:8472")]
    }))
    .await;
    let tunnel = NgrokTunnel::start(options(
        fake.clone(),
        8472,
        format!("http://{address}"),
        Duration::from_secs(5),
    ))
    .await
    .expect("the tunnel should be discovered");
    let pid = wait_for_pid(&fake);
    tunnel.shutdown().await;
    let alive = std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .expect("kill should run");
    assert!(
        !alive.success(),
        "the fake ngrok process should have been terminated"
    );
}

fn wait_for_pid(script_path: &Path) -> i32 {
    let pid_path = format!("{}.pid", script_path.display());
    for _ in 0..200 {
        if let Ok(contents) = std::fs::read_to_string(&pid_path)
            && let Ok(pid) = contents.trim().parse()
        {
            return pid;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the fake ngrok executable did not write its pid file");
}
