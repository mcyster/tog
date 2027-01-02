mod execution;
mod ngrok;
mod page;
mod random;
mod remote;
mod secret;
mod server;

use std::error::Error;
use std::fmt::{Display, Formatter};
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::Parser;
use tokio::net::TcpListener;

use ngrok::{NgrokTunnel, NgrokTunnelOptions};
use secret::CapabilitySecret;
use server::ServerState;

#[derive(Debug, Parser)]
#[command(
    name = "tog-remote",
    about = "Serve experimental tog tools over a capability-protected local HTTP interface"
)]
struct Options {
    /// Expose the server through ngrok and print the public capability URL.
    #[arg(long)]
    ngrok: bool,

    /// Local loopback port to listen on.
    #[arg(long, default_value_t = 8472)]
    port: u16,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let options = Options::parse();
    match run(options).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(options: Options) -> Result<(), RemoteError> {
    let secret = CapabilitySecret::generate();
    let toolset = remote::RemoteToolset::new_toolset().map_err(RemoteError::InvalidToolset)?;
    let executor = Arc::new(execution::ToolExecutor::new(Box::new(toolset)));
    let listener = TcpListener::bind(("127.0.0.1", options.port))
        .await
        .map_err(RemoteError::Bind)?;
    let app = server::build_app(ServerState::new(secret.clone(), executor));
    let server_task = tokio::spawn(async move { axum::serve(listener, app).await });

    println!("Listening on 127.0.0.1:{}", options.port);
    let tunnel = if options.ngrok {
        println!("Starting ngrok...");
        let tunnel = tokio::select! {
            result = NgrokTunnel::start(NgrokTunnelOptions::new(PathBuf::from("ngrok"), options.port)) => {
                result.map_err(RemoteError::Ngrok)?
            }
            _ = tokio::signal::ctrl_c() => return Ok(()),
        };
        let public_url = format!("{}/{}/tools.html", tunnel.public_url(), secret.as_str());
        announce_access(&public_url);
        Some(tunnel)
    } else {
        let local_url = format!(
            "http://127.0.0.1:{}/{}/tools.html",
            options.port,
            secret.as_str()
        );
        announce_access(&local_url);
        None
    };

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        result = server_task => {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return Err(RemoteError::Server(error)),
                Err(error) => return Err(RemoteError::ServerJoin(error)),
            }
        }
    }
    if let Some(tunnel) = tunnel {
        tunnel.shutdown().await;
    }
    Ok(())
}

fn announce_access(url: &str) {
    println!("Remote access enabled.");
    println!();
    println!("{url}");
    println!();
    println!("Press Ctrl-C to stop.");
}

#[derive(Debug)]
enum RemoteError {
    Bind(io::Error),
    InvalidToolset(tog_tool::InvalidToolset),
    Ngrok(ngrok::NgrokError),
    Server(io::Error),
    ServerJoin(tokio::task::JoinError),
}

impl Display for RemoteError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bind(error) => write!(formatter, "could not bind the local server: {error}"),
            Self::InvalidToolset(error) => {
                write!(formatter, "could not build the toolset: {error}")
            }
            Self::Ngrok(error) => Display::fmt(error, formatter),
            Self::Server(error) => write!(formatter, "the local server failed: {error}"),
            Self::ServerJoin(error) => {
                write!(formatter, "the local server task failed: {error}")
            }
        }
    }
}

impl Error for RemoteError {}
