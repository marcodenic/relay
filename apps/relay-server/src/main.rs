use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use futures::StreamExt;
use libp2p::swarm::SwarmEvent;
use libp2p::{identify, noise, relay, rendezvous, tcp, yamux};
use relay_crypto::Identity;
use tracing::info;
use tracing_subscriber::{EnvFilter, fmt};

#[derive(Debug, Parser)]
#[command(
    name = "relay-server",
    about = "Lightweight relay + rendezvous server for the Relay network"
)]
struct Cli {
    /// TCP port to listen on.
    #[arg(long, default_value_t = 6667)]
    port: u16,
    /// Directory for persistent identity.
    #[arg(long, default_value = ".data/relay-server")]
    data_dir: PathBuf,
}

#[derive(libp2p::swarm::NetworkBehaviour)]
struct ServerBehaviour {
    relay: relay::Behaviour,
    rendezvous: rendezvous::server::Behaviour,
    identify: identify::Behaviour,
}

#[tokio::main]
async fn main() -> Result<()> {
    fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .without_time()
        .init();

    let cli = Cli::parse();

    std::fs::create_dir_all(&cli.data_dir)
        .with_context(|| format!("creating data dir {:?}", cli.data_dir))?;

    let identity_path = cli.data_dir.join("identity.json");
    let identity = Identity::load_or_create(&identity_path)?;
    let mut secret = identity.secret_key_bytes();
    let keypair = libp2p::identity::Keypair::ed25519_from_bytes(&mut secret)?;
    let local_peer_id = keypair.public().to_peer_id();

    info!(%local_peer_id, "starting relay server");

    let mut swarm = libp2p::SwarmBuilder::with_existing_identity(keypair)
        .with_tokio()
        .with_tcp(
            tcp::Config::default(),
            noise::Config::new,
            yamux::Config::default,
        )?
        .with_behaviour(|key| {
            let peer_id = key.public().to_peer_id();
            Ok(ServerBehaviour {
                relay: relay::Behaviour::new(peer_id, relay::Config::default()),
                rendezvous: rendezvous::server::Behaviour::new(
                    rendezvous::server::Config::default(),
                ),
                identify: identify::Behaviour::new(identify::Config::new(
                    "/relay-server/0.1.0".to_owned(),
                    key.public(),
                )),
            })
        })?
        .with_swarm_config(|cfg| cfg.with_idle_connection_timeout(Duration::from_secs(300)))
        .build();

    let listen_addr: libp2p::Multiaddr = format!("/ip4/0.0.0.0/tcp/{}", cli.port).parse()?;
    swarm.listen_on(listen_addr)?;

    info!(port = cli.port, peer_id = %local_peer_id, "relay server listening");
    info!(
        "clients should connect with: /ip4/<PUBLIC_IP>/tcp/{}/p2p/{local_peer_id}",
        cli.port
    );

    loop {
        match swarm.select_next_some().await {
            SwarmEvent::NewListenAddr { address, .. } => {
                info!(%address, "listening on");
            }
            SwarmEvent::ConnectionEstablished {
                peer_id, endpoint, ..
            } => {
                info!(%peer_id, ?endpoint, "connection established");
            }
            SwarmEvent::ConnectionClosed { peer_id, cause, .. } => {
                info!(%peer_id, ?cause, "connection closed");
            }
            SwarmEvent::Behaviour(ServerBehaviourEvent::Relay(event)) => {
                info!(?event, "relay");
            }
            SwarmEvent::Behaviour(ServerBehaviourEvent::Rendezvous(event)) => {
                info!(?event, "rendezvous");
            }
            SwarmEvent::Behaviour(ServerBehaviourEvent::Identify(identify::Event::Received {
                peer_id,
                info,
                ..
            })) => {
                info!(%peer_id, protocols = ?info.protocols, "identify received");
            }
            _ => {}
        }
    }
}
