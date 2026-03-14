use anyhow::Result;
use clap::Parser;
use relay_app_services::{AppConfig, start};
use relay_core_model::NetworkStatus;
use tokio::io::{AsyncBufReadExt, BufReader};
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
    #[arg(long, default_value_t = 0)]
    port: u16,
}

#[tokio::main]
async fn main() -> Result<()> {
    fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| {
            EnvFilter::new("warn,relay_debug_cli=info,relay_network=info,relay_app_services=info")
        }))
        .with_target(false)
        .without_time()
        .init();

    let cli = Cli::parse();
    let mut runtime = start(AppConfig {
        nickname: cli.nickname,
        listen_port: cli.port,
        room_id: cli.room,
    })?;

    println!("relay debug client — type a message and press Enter to send");
    println!("press Ctrl-C to stop");
    print_status(runtime.status_rx.borrow().clone());

    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();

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
            maybe_msg = runtime.message_rx.recv() => {
                match maybe_msg {
                    Some(msg) => println!("<{}> {}", msg.nickname, msg.content),
                    None => break,
                }
            }
            line = lines.next_line() => {
                match line {
                    Ok(Some(text)) if !text.is_empty() => {
                        runtime.message_tx.send(text).await.ok();
                    }
                    Ok(None) => break,
                    _ => {}
                }
            }
            signal = tokio::signal::ctrl_c() => {
                signal?;
                println!("\nshutting down");
                break;
            }
        }
    }

    Ok(())
}

fn print_status(status: NetworkStatus) {
    println!(
        "status> mode={} relay={} peers={}",
        status.connection_mode, status.relay_enabled, status.connected_peers,
    );
}
