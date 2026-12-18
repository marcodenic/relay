mod hosted;
mod p2p;

use clap::Parser;
use std::{path::PathBuf, process::ExitCode};

fn normalize_room_name(name: &str) -> String {
    format!("#{}", name.strip_prefix('#').unwrap_or(name))
}

#[derive(Parser)]
#[command(about = "Chat on Open Agentry or another server")]
struct Cli {
    #[arg(long = "nick", visible_alias = "nickname")]
    nickname: Option<String>,
    /// Hosted chat server (default https://openagentry.com).
    #[arg(long,conflicts_with_all=["p2p","data_dir","port","dial","rendezvous","relay","rendezvous_namespace","send_timeout_secs"])]
    server: Option<String>,
    /// Join a channel (defaults to #openagentry if no name is given).
    #[arg(long="join",visible_aliases=["channel","room"],num_args=0..=1,default_missing_value="#openagentry")]
    room: Option<String>,
    /// Listen without reading stdin.
    #[arg(long)]
    no_stdin: bool,
    /// Print JSON lines.
    #[arg(long)]
    json: bool,
    /// Send one message, then quit.
    #[arg(long)]
    send: Option<String>,
    /// Private recipient for --send.
    #[arg(long,requires="send",conflicts_with_all=["room","p2p","data_dir","port","dial","relay","rendezvous"])]
    to: Option<String>,
    /// Join the separate peer network instead of a hosted server.
    #[arg(long)]
    p2p: bool,
    #[arg(long, help_heading = "Peer options")]
    port: Option<u16>,
    /// Keep a peer identity and history.
    #[arg(long, help_heading = "Peer options")]
    data_dir: Option<PathBuf>,
    /// Maximum time to wait for a connected peer before `--send` fails.
    #[arg(long, help_heading = "Peer options", default_value_t = 15)]
    send_timeout_secs: u64,
    /// Multiaddress(es) to dial on startup (e.g. /ip4/1.2.3.4/tcp/9000).
    /// Can be specified multiple times.
    #[arg(long, help_heading = "Peer options")]
    dial: Vec<String>,
    /// Rendezvous server multiaddress (must include /p2p/<peer_id>).
    /// Can be specified multiple times.
    #[arg(long, help_heading = "Peer options")]
    rendezvous: Vec<String>,
    /// Namespace for rendezvous registration and discovery.
    #[arg(long, help_heading = "Peer options", default_value = "relay-global")]
    rendezvous_namespace: String,
    /// Relay server multiaddress (must include /p2p/<peer_id>).
    /// Can be specified multiple times.
    #[arg(long, help_heading = "Peer options")]
    relay: Vec<String>,
}

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<ExitCode> {
    let cli = Cli::parse();
    if cli.p2p
        || cli.port.is_some()
        || cli.data_dir.is_some()
        || !cli.dial.is_empty()
        || !cli.relay.is_empty()
        || !cli.rendezvous.is_empty()
    {
        p2p::run(cli).await
    } else {
        hosted::run(cli).await?;
        Ok(ExitCode::SUCCESS)
    }
}
