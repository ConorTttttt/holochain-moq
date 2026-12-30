//! `holochain-moq-app-web`: the local browser control surface (Stage 14H.1) over the
//! existing `holochain_moq_app::App` application layer.
//!
//! Startup mirrors `crates/app`'s own CLI shell exactly (connect to the conductor, load
//! identity, enter `Ready`) and then, additionally, starts a loopback-only HTTP server
//! serving both the API and the static frontend from the same origin. See
//! `crates/app-web/README.md` for the API, the security model, and what is deliberately
//! not implemented yet (browser video, WebSocket/SSE, authentication beyond loopback).

mod audio_queue;
mod audio_wire;
mod audio_ws;
mod build_info;
mod config;
mod diag;
mod guard;
mod ownership;
mod routes;
mod stream_config;
mod telemetry;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_audio_bridge;
mod video_ws;
mod view;
mod wire;

use anyhow::{ensure, Context, Result};
use clap::Parser;
use holochain_moq_app::App;
use holochain_moq_hdk_bridge::{
    Admin, ConductorConfig, HolochainPeerDirectory, HolochainSocialDirectory, CLOSE_LIMIT,
    DEFAULT_SOCIAL_ROLE_NAME,
};
use holochain_moq_node::{RealtimeNode, SocialDirectory};
use holochain_moq_realtime::{AdmissionIdentity, AdmissionSigner};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

/// Chosen not to collide with `screenshare`/`crates/app`'s own conventions
/// (`4443` is the default MoQ/QUIC bind, `4444` the default Holochain admin port).
const DEFAULT_PORT: u16 = 4480;

/// Longest a shutdown waits for a live share/watch to end before exiting anyway.
const SHUTDOWN_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Resolves on SIGINT (Ctrl-C) or, on Unix, SIGTERM.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
}

#[derive(Parser)]
struct Args {
    /// The `conductor-config.yaml` of your Holochain data. Holochain then runs inside this program's
    /// own helper, without an admin port, and you are asked for the passphrase.
    #[arg(long, required_unless_present = "admin", conflicts_with = "admin")]
    holochain_config: Option<PathBuf>,
    /// For tests and development: the open admin port of a conductor that already runs. Every
    /// program on this computer can use such a port.
    #[arg(long)]
    admin: Option<SocketAddr>,
    /// The installed app id of the moq_directory hApp.
    #[arg(long, default_value = "moq_directory")]
    app_id: String,
    /// Optional installed app id hosting the `moq_social` DNA (defaults to `--app-id`).
    #[arg(long)]
    social_app_id: Option<String>,
    /// Role name of the `moq_social` DNA cell.
    #[arg(long, default_value = DEFAULT_SOCIAL_ROLE_NAME)]
    social_role: String,
    /// Loopback address for the local HTTP control surface.
    #[arg(long, default_value = "127.0.0.1")]
    bind: IpAddr,
    /// Port for the local HTTP control surface.
    #[arg(long, default_value_t = DEFAULT_PORT)]
    port: u16,
    /// Loopback UDP port for outgoing shares (default 4443). Use 0 for an ephemeral port.
    #[arg(long, conflicts_with = "media_bind")]
    media_port: Option<u16>,
    /// Publisher UDP bind address (default 127.0.0.1:4443).
    #[arg(long)]
    media_bind: Option<SocketAddr>,
    /// Publisher address advertised to viewers. Required for wildcard media binds.
    #[arg(long)]
    media_advertise: Option<SocketAddr>,
    /// Synthetic capture resolution. Standard uses 1280x720, compact uses 320x180.
    #[arg(long, value_enum, default_value = "standard")]
    synthetic_profile: config::SyntheticProfile,
}

impl Args {
    fn media_bind(&self) -> Result<SocketAddr> {
        let mut bind = self.media_bind.unwrap_or(config::DEFAULT_MEDIA_BIND);
        if let Some(port) = self.media_port {
            bind.set_port(port);
        }
        ensure!(
            !bind.ip().is_unspecified() || self.media_advertise.is_some(),
            "a wildcard --media-bind requires a concrete --media-advertise address"
        );
        if let Some(advertise) = self.media_advertise {
            ensure!(
                !advertise.ip().is_unspecified()
                    && !advertise.ip().is_multicast()
                    && advertise.port() != 0,
                "--media-advertise requires a concrete unicast address and a nonzero port"
            );
            ensure!(
                bind.port() != 0,
                "--media-advertise requires a fixed media bind port"
            );
            ensure!(
                !bind.ip().is_loopback() || advertise.ip().is_loopback(),
                "a loopback media socket cannot advertise a remote address"
            );
        }
        Ok(bind)
    }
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
    ensure!(args.bind.is_loopback(), "--bind must be a loopback address");
    ensure!(
        args.admin.is_none_or(|admin| admin.ip().is_loopback()),
        "--admin must be a loopback address"
    );
    let media_bind = args.media_bind()?;

    // Startup: identical to `crates/app`'s own CLI - start Holochain on existing data (or use a
    // running conductor), construct the Holochain-backed directory, load identity, reach `Ready`.
    // Creating that data stays outside this binary, exactly as it does for `holochain-moq-app`.
    let social_app_id = args.social_app_id.unwrap_or_else(|| args.app_id.clone());
    let mut app_ids = vec![args.app_id.clone(), social_app_id.clone()];
    app_ids.dedup();
    let admin = Admin::from_options(args.holochain_config.as_deref(), args.admin, &app_ids)
        .await
        .context("starting Holochain")?;
    let directory =
        HolochainPeerDirectory::connect(ConductorConfig::new(admin.clone(), args.app_id))
            .await
            .context("connecting to the Holochain conductor")?;
    directory
        .prepare_signing()
        .await
        .context("creating the credential for joining private sessions")?;
    // Stage 15.2: how a browser Watch proves *this process's own* Holochain identity to a
    // private session (Stage 14F). The proof is signed through this app's own conductor
    // connection (`HolochainPeerDirectory::sign_admission_proof` - a zome call, since the
    // real agent key never leaves lair), exactly as `screenshare`'s CLI `watch` builds it.
    // Nothing the browser sends can choose the identity: there is no agent parameter on any
    // route, and the signer can only ever sign as this conductor's agent.
    let sign: AdmissionSigner = {
        let directory = directory.clone();
        Arc::new(move |session_id, challenge| {
            let directory = directory.clone();
            Box::pin(async move {
                directory
                    .sign_admission_proof(session_id, challenge)
                    .await
                    .map_err(anyhow::Error::new)
            })
        })
    };
    // The agent is known BEFORE signing (admission v2 checks the signer's answer against it).
    let identity = AdmissionIdentity::new(directory.local_agent(), sign);
    let mut app =
        App::starting(RealtimeNode::new(directory.clone())).with_admission_identity(identity);
    app.connect().await.context("loading the local identity")?;
    let bi = build_info::build_info();
    // The agent key is identity data: debug level only (R14).
    tracing::debug!(agent = %app.agent().await?, "local identity loaded");
    tracing::info!(
        version = bi.version,
        git_sha = bi.git_short_sha,
        dirty = ?bi.dirty,
        profile = bi.profile,
        target = bi.target,
        "connected and ready"
    );

    let mut handle = routes::AppHandle::new(app);
    handle.media_bind = media_bind;
    handle.media_advertise = args.media_advertise;
    handle.synthetic_profile = args.synthetic_profile;
    let mut social_cfg = ConductorConfig::new(admin.clone(), social_app_id);
    social_cfg.role_name = args.social_role;
    let mut social_connection = None;
    match HolochainSocialDirectory::connect(social_cfg).await {
        Ok(social) => {
            social_connection = Some(social.clone());
            tracing::info!("connected to durable social DNA (moq_social)");
            let social: Arc<dyn SocialDirectory> = Arc::new(social);
            handle = handle.with_social(social);
        }
        Err(err) => {
            tracing::warn!(
                "moq_social DNA not connected ({err}); /api/social/* routes will return 503"
            );
        }
    }
    // A Watch whose page went away is left, not kept alive forever (Stage 15.3).
    routes::spawn_abandoned_watch_watchdog(
        handle.clone(),
        std::time::Duration::from_secs(30),
        std::time::Duration::from_secs(5),
    );
    let handle_for_shutdown = handle.clone();
    let router = routes::router_with_policy(handle, guard::HostPolicy::for_bind(args.bind));

    let addr = SocketAddr::new(args.bind, args.port);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding the local HTTP control surface on {addr}"))?;
    tracing::info!("listening on http://{}", listener.local_addr()?);
    let result = tokio::select! {
        served = axum::serve(listener, router) => served.context("running the HTTP server"),
        _ = shutdown_signal() => {
            tracing::info!("shutdown requested");
            let clean = routes::shutdown_app(&handle_for_shutdown, SHUTDOWN_LIMIT).await;
            if !clean {
                tracing::warn!("shutdown: gave up waiting after {SHUTDOWN_LIMIT:?}");
            }
            // Let an open video socket observe the end and close itself (it polls every
            // 20ms) before the runtime drops it.
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            Ok(())
        }
    };
    // Last, because ending a share still writes to the directory.
    let revoke = async {
        if let Err(e) = directory.close().await {
            tracing::warn!("shutdown: could not revoke the directory credentials: {e}");
        }
        if let Some(social) = &social_connection {
            if let Err(e) = social.close().await {
                tracing::warn!("shutdown: could not revoke the social credentials: {e}");
            }
        }
    };
    if tokio::time::timeout(CLOSE_LIMIT, revoke).await.is_err() {
        tracing::warn!("shutdown: gave up revoking credentials after {CLOSE_LIMIT:?}");
    }
    admin.stop().await;
    result
}
