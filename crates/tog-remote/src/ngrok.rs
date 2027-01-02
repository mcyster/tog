#[cfg(test)]
mod tests;

use std::error::Error;
use std::fmt::{Display, Formatter};
use std::io;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};

const DEFAULT_AGENT_API_URL: &str = "http://127.0.0.1:4040";
const DEFAULT_STARTUP_TIMEOUT: Duration = Duration::from_secs(15);
const POLL_INTERVAL: Duration = Duration::from_millis(150);
const CAPTURED_OUTPUT_BYTES: usize = 4096;
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(1);

pub struct NgrokTunnelOptions {
    pub executable: PathBuf,
    pub port: u16,
    pub agent_api_url: String,
    pub startup_timeout: Duration,
}

impl NgrokTunnelOptions {
    pub fn new(executable: PathBuf, port: u16) -> Self {
        Self {
            executable,
            port,
            agent_api_url: DEFAULT_AGENT_API_URL.to_owned(),
            startup_timeout: DEFAULT_STARTUP_TIMEOUT,
        }
    }
}

#[derive(Debug)]
pub struct NgrokTunnel {
    child: Child,
    public_url: String,
}

impl NgrokTunnel {
    pub async fn start(options: NgrokTunnelOptions) -> Result<Self, NgrokError> {
        let mut child = spawn_ngrok(&options)?;
        match discover_public_url(&mut child, &options).await {
            Ok(public_url) => Ok(Self { child, public_url }),
            Err(error) => {
                let _ = terminate_and_reap(&mut child).await;
                Err(error)
            }
        }
    }

    pub fn public_url(&self) -> &str {
        &self.public_url
    }

    pub async fn shutdown(self) {
        let mut child = self.child;
        let _ = terminate_and_reap(&mut child).await;
    }
}

fn spawn_ngrok(options: &NgrokTunnelOptions) -> Result<Child, NgrokError> {
    let mut command = Command::new(&options.executable);
    command
        .arg("http")
        .arg(format!("127.0.0.1:{}", options.port))
        .env_clear()
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    if let Some(home) = std::env::var_os("HOME") {
        command.env("HOME", home);
    }
    if let Some(auth_token) = std::env::var_os("NGROK_AUTHTOKEN") {
        command.env("NGROK_AUTHTOKEN", auth_token);
    }
    if let Some(config) = std::env::var_os("NGROK_CONFIG") {
        command.env("NGROK_CONFIG", config);
    }
    command.spawn().map_err(NgrokError::SpawnFailed)
}

async fn discover_public_url(
    child: &mut Child,
    options: &NgrokTunnelOptions,
) -> Result<String, NgrokError> {
    let deadline = tokio::time::Instant::now() + options.startup_timeout;
    let mut last_api_error = None;
    loop {
        if let Some(status) = child.try_wait().map_err(NgrokError::WaitFailed)? {
            let output = capture_output(child).await;
            return Err(NgrokError::ChildExited { status, output });
        }
        match fetch_tunnels(&options.agent_api_url).await {
            Ok(tunnels) => {
                if let Some(public_url) = matching_public_url(&tunnels, options.port) {
                    return Ok(public_url);
                }
            }
            Err(error) => last_api_error = Some(error),
        }
        if tokio::time::Instant::now() >= deadline {
            let _ = terminate_and_reap(child).await;
            let output = capture_output(child).await;
            return Err(NgrokError::TunnelNotReady {
                output,
                last_api_error,
            });
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

async fn fetch_tunnels(agent_api_url: &str) -> Result<Vec<Tunnel>, String> {
    let url = format!("{}/api/tunnels", agent_api_url.trim_end_matches('/'));
    let response = reqwest::get(&url)
        .await
        .map_err(|error| format!("the ngrok agent API could not be reached: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "the ngrok agent API returned HTTP {}",
            response.status()
        ));
    }
    let list: TunnelList = response
        .json()
        .await
        .map_err(|error| format!("the ngrok agent API returned invalid JSON: {error}"))?;
    Ok(list.tunnels)
}

fn matching_public_url(tunnels: &[Tunnel], port: u16) -> Option<String> {
    tunnels
        .iter()
        .filter(|tunnel| tunnel.protocol == "https")
        .find(|tunnel| forwards_to_loopback(&tunnel.config.addr, port))
        .map(|tunnel| tunnel.public_url.clone())
}

fn forwards_to_loopback(addr: &str, port: u16) -> bool {
    let addr = addr
        .strip_prefix("http://")
        .or_else(|| addr.strip_prefix("https://"))
        .unwrap_or(addr);
    let Some((host, port_text)) = addr.rsplit_once(':') else {
        return false;
    };
    port_text == port.to_string() && matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1")
}

async fn terminate_and_reap(child: &mut Child) -> io::Result<ExitStatus> {
    let _ = child.start_kill();
    child.wait().await
}

async fn capture_output(child: &mut Child) -> String {
    let deadline = tokio::time::Instant::now() + CAPTURE_TIMEOUT;
    let mut captured = Vec::new();
    if let Some(mut standard_output) = child.stdout.take() {
        read_pipe(&mut standard_output, &mut captured, deadline).await;
    }
    if let Some(mut standard_error) = child.stderr.take() {
        read_pipe(&mut standard_error, &mut captured, deadline).await;
    }
    captured.truncate(CAPTURED_OUTPUT_BYTES);
    String::from_utf8_lossy(&captured).into_owned()
}

async fn read_pipe<Reader>(
    pipe: &mut Reader,
    captured: &mut Vec<u8>,
    deadline: tokio::time::Instant,
) where
    Reader: tokio::io::AsyncRead + Unpin,
{
    let mut chunk = [0_u8; 1024];
    loop {
        if captured.len() >= CAPTURED_OUTPUT_BYTES {
            return;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return;
        }
        let read = tokio::time::timeout(
            deadline.saturating_duration_since(now),
            pipe.read(&mut chunk),
        )
        .await;
        match read {
            Ok(Ok(0)) => return,
            Ok(Ok(count)) => captured.extend_from_slice(&chunk[..count]),
            Ok(Err(_)) => return,
            Err(_) => return,
        }
    }
}

#[derive(Debug, Deserialize)]
struct TunnelList {
    tunnels: Vec<Tunnel>,
}

#[derive(Debug, Deserialize)]
struct Tunnel {
    public_url: String,
    #[serde(rename = "proto")]
    protocol: String,
    config: TunnelConfig,
}

#[derive(Debug, Deserialize)]
struct TunnelConfig {
    addr: String,
}

#[derive(Debug)]
pub enum NgrokError {
    SpawnFailed(io::Error),
    WaitFailed(io::Error),
    ChildExited {
        status: ExitStatus,
        output: String,
    },
    TunnelNotReady {
        output: String,
        last_api_error: Option<String>,
    },
}

impl Display for NgrokError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SpawnFailed(error) => write!(formatter, "could not start ngrok: {error}"),
            Self::WaitFailed(error) => {
                write!(formatter, "could not check the ngrok process: {error}")
            }
            Self::ChildExited { status, output } => {
                write!(
                    formatter,
                    "ngrok exited during startup ({status}): {output}"
                )
            }
            Self::TunnelNotReady {
                output,
                last_api_error,
            } => {
                write!(formatter, "ngrok did not establish a tunnel in time")?;
                if let Some(error) = last_api_error {
                    write!(formatter, " (agent API: {error})")?;
                }
                write!(formatter, ": {output}")
            }
        }
    }
}

impl Error for NgrokError {}
