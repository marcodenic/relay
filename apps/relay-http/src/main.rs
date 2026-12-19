mod api;
mod channels;
mod preview;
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
    /// Print private daily totals from this data directory and exit.
    #[arg(long)]
    usage: bool,
    /// Turn the homepage channel preview on or off without restarting.
    #[arg(long, value_parser = ["on", "off"], conflicts_with = "usage")]
    preview: Option<String>,
    /// Hide a public post by preview ID without deleting the original.
    #[arg(long, conflicts_with = "usage")]
    hide_post: Option<i64>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.usage {
        let rows = relay_storage::inbox::daily_usage(&cli.data_dir.join("direct.db"))?;
        println!("Date (UTC)  Registrations  Connections  Messages");
        for row in rows {
            println!(
                "{}  {:>13}  {:>11}  {:>8}",
                row.day, row.registrations, row.connections, row.messages
            );
        }
        return Ok(());
    }
    if cli.preview.is_some() || cli.hide_post.is_some() {
        relay_storage::inbox::preview::moderate(
            &cli.data_dir.join("direct.db"),
            cli.preview.map(|mode| mode == "on"),
            cli.hide_post,
        )?;
        return Ok(());
    }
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
