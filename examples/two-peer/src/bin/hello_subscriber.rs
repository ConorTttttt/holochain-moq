//! Milestone 10 ("hello-stream"), subscriber side (Bob).
//!
//! Dials a publisher directly over QUIC/MoQ (no relay, no Holochain) and
//! prints every ephemeral object it receives.

use anyhow::Result;
use clap::Parser;
use holochain_moq_realtime::{transport::Subscription, MoqSubscribeNode, SubscribeTransport};
use url::Url;

#[derive(Parser)]
struct Args {
    /// The publisher's URL, e.g. https://127.0.0.1:4443
    #[arg(long)]
    url: Url,

    /// The publisher's certificate fingerprint (64 hex chars) as printed by hello-publisher.
    #[arg(long)]
    fingerprint: String,

    /// MoQ broadcast namespace to subscribe within.
    #[arg(long, default_value = "alice")]
    namespace: String,

    /// Track name within the namespace.
    #[arg(long, default_value = "hello")]
    track: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    // Release builds refuse to run with SSLKEYLOGFILE set (TLS secrets would reach disk).
    holochain_moq_realtime::quic_transport::refuse_if_sslkeylogfile_set()?;
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,quinn=warn")),
        )
        .init();

    let args = Args::parse();

    // The publisher uses a locally-generated self-signed certificate (see
    // holochain_moq_realtime::certs); we pin exactly the fingerprint it printed.
    let identity = holochain_moq_realtime::transport_identity_from_hex(&args.fingerprint)
        .map_err(anyhow::Error::msg)?;
    let mut node =
        MoqSubscribeNode::new_with_pinned_identity(args.url.clone(), &args.namespace, identity)?;

    println!("connecting to {}...", args.url);
    node.connect().await?;

    let mut subscription = node.subscribe(&args.track).await?;
    println!(
        "subscribed to {}/{} - waiting for data",
        args.namespace, args.track
    );

    while let Some(payload) = subscription.recv().await? {
        let text = String::from_utf8_lossy(&payload);
        println!("received: {text}");
    }

    println!("publisher closed the track");
    Ok(())
}
