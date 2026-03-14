use anyhow::Result;
use clap::Parser;
use relay_app_services::{AppConfig, start};
use relay_core_model::NetworkStatus;
use tokio::select;
use tracing_subscriber::{EnvFilter, fmt};

#[derive(Debug, Parser)]
#[command(
    name = "relay-debug-cli",
    about = "Terminal-first debug client for the relay workspace"
)]
struct Cli {
    #[arg(long, default_value = "guest")]
    nickname: String,
    #[arg(long, default_value = "chat/global/v1")]
    room: String,
    #[arg(long, default_value = "relay://local-vps/rendezvous")]
    rendezvous: Vec<String>,
    #[arg(long, default_value_t = false)]
    relay: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("relay_debug_cli=info")),
        )
        .with_target(false)
        .without_time()
        .init();

    let cli = Cli::parse();
    let mut runtime = start(AppConfig {
        nickname: cli.nickname,
        relay_enabled: cli.relay,
        rendezvous_nodes: cli.rendezvous,
        room_id: cli.room,
    })?;

    println!("relay debug client");
    println!("press Ctrl-C to stop");
    print_status(runtime.status_rx.borrow().clone());

    loop {
        select! {
            changed = runtime.status_rx.changed() => {
                if changed.is_err() {
                    break;
                }

                print_status(runtime.status_rx.borrow().clone());
            }
            maybe_event = runtime.log_rx.recv() => {
                match maybe_event {
                    Some(event) => println!("info> {event}"),
                    None => break,
                }
            }
            signal = tokio::signal::ctrl_c() => {
                signal?;
                println!("shutting down");
                break;
            }
        }
    }

    Ok(())
}

fn print_status(status: NetworkStatus) {
    println!(
        "status> mode={} relay={} peers={} rendezvous={}",
        status.connection_mode,
        status.relay_enabled,
        status.connected_peers,
        status.rendezvous_nodes.join(", ")
    );
}
