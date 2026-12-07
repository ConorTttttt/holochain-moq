//! Phase 4 demo, subscriber side (Bob): prints every generated frame until
//! the publisher ends the track (clean) or the connection fails (error).
//! Pins the publisher's self-signed certificate by fingerprint.

use anyhow::Result;
use clap::Parser;
use holochain_moq_realtime::{
    transport::Subscription, GeneratedFrame, MoqSubscribeNode, SubscribeTransport,
};
use url::Url;

#[derive(Parser)]
struct Args {
    #[arg(long)]
    url: Url,
    /// The publisher's certificate fingerprint (64 hex chars) as printed by generated-publisher.
    #[arg(long)]
    fingerprint: String,
    #[arg(long, default_value = "alice")]
    namespace: String,
    #[arg(long, default_value = "generated")]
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

    let identity = holochain_moq_realtime::transport_identity_from_hex(&args.fingerprint)
        .map_err(anyhow::Error::msg)?;
    let mut node =
        MoqSubscribeNode::new_with_pinned_identity(args.url.clone(), &args.namespace, identity)?;
    node.connect().await?;
    let mut subscription = node.subscribe(&args.track).await?;
    println!("subscribed to {}/{}", args.namespace, args.track);

    while let Some(payload) = subscription.recv().await? {
        let frame = GeneratedFrame::decode(&payload)?;
        println!("frame {} (t={} ms)", frame.sequence, frame.timestamp_ms);
    }
    println!("publisher ended the stream");
    Ok(())
}
