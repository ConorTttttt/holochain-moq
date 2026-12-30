//! Runs Holochain for the application that started this program, without an admin port.
//!
//! Holochain's admin port has no password, so any program on the computer that can connect to it
//! controls the user's identity. Here the port does not exist. The application sends its admin
//! requests over a private channel (`crates/conductor-channel`), and only the few that it needs are
//! accepted. The normal app port stays: it requires a token that only an admin request can issue.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, ensure, Context};
use clap::Parser;
use holochain::conductor::api::{
    AdminInterfaceApi, AdminRequest, AdminResponse, ExternalApiWireError,
};
use holochain::conductor::config::{ConductorConfig, KeystoreConfig};
use holochain::conductor::{Conductor, ConductorHandle};
use holochain_moq_conductor_channel::{inherited, read_frame, write_frame, Reader, Started, Writer};
use holochain_serialized_bytes::{decode, encode};

/// How long Holochain may take to shut down after the application has gone.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(20);

/// Deep futures in unoptimized builds need more than Windows' 1 MiB main thread.
const STACK_BYTES: usize = 8 * 1024 * 1024;

/// Runs Holochain for the holochain-moq application. Not meant to be started by hand.
#[derive(Debug, Parser)]
#[command(version)]
struct Args {
    /// The `conductor-config.yaml` of the Holochain data to use. Its admin ports are ignored.
    #[arg(long)]
    config: PathBuf,
    /// An installed app whose old credentials are cancelled at start. May be repeated.
    #[arg(long = "app-id", required = true)]
    app_ids: Vec<String>,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => exit_now(),
        Err(e) => {
            eprintln!("holochain-moq-conductor: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<()> {
    // Before the passphrase arrives.
    protect_process().context("protecting the process from other programs")?;
    let args = Args::parse();
    init_logging()?;
    // Fails only if a provider is already installed.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(STACK_BYTES)
        .build()?;
    let served = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(STACK_BYTES)
            .spawn_scoped(scope, || runtime.block_on(serve(args)))
            .map(|thread| thread.join())
    })?;
    // On Windows a read of standard input can still be pending.
    runtime.shutdown_background();
    served.unwrap_or_else(|_| bail!("Holochain crashed"))
}

/// Leave without running C exit handlers: Holochain's database threads may still be closing their
/// files, and OpenSSL's handler would free memory that they use (see `crates/holochain-e2e`).
#[cfg(unix)]
fn exit_now() -> ExitCode {
    // SAFETY: ends the process; nothing of ours is left to clean up.
    unsafe { libc::_exit(0) }
}

#[cfg(not(unix))]
fn exit_now() -> ExitCode {
    ExitCode::SUCCESS
}

/// Stop other programs of the same user from reading this process's memory or opening its channel.
/// Windows has no equivalent for an ordinary program.
#[cfg(target_os = "linux")]
fn protect_process() -> std::io::Result<()> {
    // SAFETY: a plain system call without pointers.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn protect_process() -> std::io::Result<()> {
    Ok(())
}

fn init_logging() -> anyhow::Result<()> {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("warn"))
        // At debug level Holochain logs whole admin requests and answers, secrets included.
        .add_directive("holochain::conductor::api=info".parse()?);
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
    Ok(())
}

async fn serve(args: Args) -> anyhow::Result<()> {
    let (mut reader, mut writer) =
        inherited().context("this program must be started by the application")?;
    let passphrase = read_frame(&mut reader)
        .await?
        .context("the application closed the channel")?;

    let started = start_conductor(&args.config, passphrase).await;
    let conductor = match started {
        Ok(conductor) => conductor,
        Err(e) => {
            let answer: Started = Err(format!("{e:#}"));
            write_frame(&mut writer, &encode(&answer)?).await?;
            return Err(e);
        }
    };
    let api = AdminInterfaceApi::new(conductor.clone());
    cancel_old_credentials(&api, &args.app_ids).await;

    // Whatever ends this, Holochain is shut down properly.
    let served = answer_requests(&api, &mut reader, &mut writer).await;
    if tokio::time::timeout(SHUTDOWN_LIMIT, conductor.shutdown())
        .await
        .is_err()
    {
        tracing::warn!("Holochain did not shut down in {SHUTDOWN_LIMIT:?}");
    }
    served
}

async fn start_conductor(config: &Path, passphrase: Vec<u8>) -> anyhow::Result<ConductorHandle> {
    let config = without_admin_port(
        ConductorConfig::load_yaml(config)
            .with_context(|| format!("reading {}", config.display()))?,
    )?;
    let passphrase = Arc::new(Mutex::new(sodoken::LockedArray::from(passphrase)));
    Ok(Conductor::builder()
        .config(config)
        .passphrase(Some(passphrase))
        .no_print_setup()
        .build()
        .await?)
}

fn without_admin_port(mut config: ConductorConfig) -> anyhow::Result<ConductorConfig> {
    // A keystore in another process would be one more thing that other programs can reach.
    ensure!(
        matches!(config.keystore, KeystoreConfig::LairServerInProc { .. }),
        "the keystore must run inside Holochain (`type: lair_server_in_proc`)"
    );
    match &config.data_root_path {
        Some(path) => ensure!(path.is_dir(), "{} does not exist", path.display()),
        None => bail!("the configuration has no `data_root_path`"),
    }
    config.admin_interfaces = None;
    Ok(config)
}

/// Nobody else can hold a valid credential for these apps now: this process has just started, and
/// only its application can create one. So whatever is still granted was left behind by an earlier
/// run, or by another program while there was an admin port.
async fn cancel_old_credentials(api: &AdminInterfaceApi, app_ids: &[String]) {
    for app_id in app_ids {
        let listed = handle(
            api,
            AdminRequest::ListCapabilityGrants {
                installed_app_id: app_id.clone(),
                include_revoked: false,
            },
        )
        .await;
        let cells = match listed {
            AdminResponse::CapabilityGrantsInfo(info) => info.0,
            other => {
                tracing::warn!("could not list the old credentials of {app_id:?}: {other:?}");
                continue;
            }
        };
        for (cell_id, grants) in cells {
            for grant in grants {
                let revoked = handle(
                    api,
                    AdminRequest::RevokeZomeCallCapability {
                        action_hash: grant.action_hash,
                        cell_id: cell_id.clone(),
                    },
                )
                .await;
                if !matches!(revoked, AdminResponse::ZomeCallCapabilityRevoked) {
                    tracing::warn!("could not cancel an old credential: {revoked:?}");
                }
            }
        }
    }
}

/// Returns when the application closes the channel.
async fn answer_requests(
    api: &AdminInterfaceApi,
    reader: &mut Reader,
    writer: &mut Writer,
) -> anyhow::Result<()> {
    write_frame(writer, &encode(&Started::Ok(()))?).await?;
    while let Some(request) = read_frame(reader).await? {
        let request: AdminRequest = decode(&request)?;
        let answer = if is_allowed(&request) {
            handle(api, request).await
        } else {
            error("this admin request is not allowed")
        };
        write_frame(writer, &encode(&answer)?).await?;
    }
    Ok(())
}

/// The requests that `crates/hdk-bridge` makes. Everything else is refused, above all opening an
/// admin port.
fn is_allowed(request: &AdminRequest) -> bool {
    match request {
        AdminRequest::ListApps { .. }
        | AdminRequest::ListCapabilityGrants { .. }
        | AdminRequest::GrantZomeCallCapability(_)
        | AdminRequest::RevokeZomeCallCapability { .. }
        | AdminRequest::ListAppInterfaces
        | AdminRequest::IssueAppAuthenticationToken(_) => true,
        // Without an address the port is reachable from this computer only.
        AdminRequest::AttachAppInterface {
            danger_bind_addr, ..
        } => danger_bind_addr.is_none(),
        _ => false,
    }
}

async fn handle(api: &AdminInterfaceApi, request: AdminRequest) -> AdminResponse {
    api.handle_request(Ok(request))
        .await
        .unwrap_or_else(|e| error(&e.to_string()))
}

fn error(text: &str) -> AdminResponse {
    AdminResponse::Error(ExternalApiWireError::InternalError(text.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use holochain_client::AllowedOrigins;

    fn attach(danger_bind_addr: Option<&str>) -> AdminRequest {
        AdminRequest::AttachAppInterface {
            port: None,
            danger_bind_addr: danger_bind_addr.map(str::to_string),
            allowed_origins: AllowedOrigins::Any,
            installed_app_id: None,
        }
    }

    #[test]
    fn only_requests_that_the_applications_need_are_allowed() {
        assert!(is_allowed(&AdminRequest::ListApps {
            status_filter: None
        }));
        assert!(is_allowed(&attach(None)));
        for refused in [
            attach(Some("0.0.0.0")),
            AdminRequest::AddAdminInterfaces(vec![]),
            AdminRequest::GenerateAgentPubKey,
            AdminRequest::DumpConductorState,
            AdminRequest::UninstallApp {
                installed_app_id: "app".into(),
                force: true,
            },
        ] {
            assert!(!is_allowed(&refused), "{refused:?}");
        }
    }

    #[test]
    fn the_admin_port_is_removed_and_other_keystores_are_refused() {
        let config = |keystore| ConductorConfig {
            data_root_path: Some(std::env::temp_dir().into()),
            keystore,
            admin_interfaces: Some(vec![]),
            ..Default::default()
        };
        let own = KeystoreConfig::LairServerInProc { lair_root: None };
        assert_eq!(
            without_admin_port(config(own)).unwrap().admin_interfaces,
            None
        );
        assert!(without_admin_port(config(KeystoreConfig::DangerTestKeystore)).is_err());
    }
}
