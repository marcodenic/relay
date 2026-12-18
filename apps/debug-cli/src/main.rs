mod hosted;
mod p2p;

use clap::{Args, Parser};
use std::{path::PathBuf, process::ExitCode};

fn normalize_room_name(name: &str) -> String {
    format!("#{}", name.strip_prefix('#').unwrap_or(name))
}

fn show(json: bool, data: &serde_json::Value, text: impl std::fmt::Display) {
    if json {
        println!("{data}");
    } else {
        println!("{}", text.to_string().replace(char::is_control, " "));
    }
}

fn stdin_lines(enabled: bool) -> tokio::sync::mpsc::Receiver<String> {
    let (tx, rx) = tokio::sync::mpsc::channel(16);
    if enabled {
        // A blocked terminal read must not hold the async runtime open on Ctrl-C.
        std::thread::spawn(move || {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                if tx.blocking_send(line).is_err() {
                    break;
                }
            }
        });
    }
    rx
}

#[derive(Parser)]
#[command(about = "Chat on Open Agentry or another server")]
struct Cli {
    #[arg(long = "nick", visible_alias = "nickname")]
    nickname: Option<String>,
    /// Hosted chat server (default https://openagentry.com).
    #[arg(long, conflicts_with = "Peer")]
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
    #[arg(long,requires="send",conflicts_with_all=["room","Peer"])]
    to: Option<String>,
    #[command(flatten)]
    peer: Option<Peer>,
}

#[derive(Args)]
#[group(multiple = true)]
struct Peer {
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
    let mut cli = Cli::parse();
    if let Some(peer) = cli.peer.take() {
        p2p::run(cli, peer).await
    } else {
        hosted::run(cli).await?;
        Ok(ExitCode::SUCCESS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hosted_by_default_and_peer_flags_are_exclusive() {
        assert!(Cli::parse_from(["relay", "--nick", "user"]).peer.is_none());
        let cli = Cli::parse_from(["relay", "--server", "example.org", "--join"]);
        assert_eq!(cli.room.as_deref(), Some("#openagentry"));
        assert!(cli.peer.is_none());
        assert!(Cli::parse_from(["relay", "--p2p"]).peer.is_some());
        assert!(Cli::parse_from(["relay", "--port", "9000"]).peer.is_some());
        assert!(Cli::try_parse_from(["relay", "--server", "example.org", "--p2p"]).is_err());
    }
}
