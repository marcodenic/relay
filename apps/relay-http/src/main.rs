mod api;
mod channels;
mod session;
mod socket;
#[cfg(test)]
mod tests;
mod web;

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use tokio::net::TcpListener;

#[derive(Parser)]
#[command(about = "Relay HTTP and WebSocket chat")]
struct Cli {
    #[arg(long, default_value_t = 8787)]
    port: u16,
    #[arg(long, default_value = ".data/relay-http")]
    data_dir: PathBuf,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let page = web::page(std::env::var("RELAY_PUBLIC_HOST").ok().as_deref())?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, cli.port)).await?;
    let session = session::Session::open(&cli.data_dir)?;
    println!("Relay listening on http://{}", listener.local_addr()?);
    let cleanup = session.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            if cleanup.run(|state| state.expire()).await.is_err() {
                eprintln!("Relay nickname cleanup failed");
            }
        }
    });
    axum::serve(listener, api::router(session, page)).await?;
    Ok(())
}
