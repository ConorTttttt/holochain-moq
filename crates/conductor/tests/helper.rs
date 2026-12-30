//! The helper program on real Holochain data. Linux and Windows.

use std::future::Future;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use holochain::conductor::api::{AdminInterfaceApi, AdminInterfaceConfig, InterfaceDriver};
use holochain::conductor::config::{ConductorConfig, KeystoreConfig};
use holochain::conductor::Conductor;
use holochain::prelude::{AppBundleSource, InstallAppPayload};
use holochain_client::{AllowedOrigins, AppWebsocket, ClientAgentSigner};
use holochain_moq_conductor_channel::{
    AdminRequest, AdminResponse, ConductorError, ConductorProcess,
};
use holochain_moq_hdk_bridge::{Admin, ConductorConfig as BridgeConfig, HolochainPeerDirectory};
use holochain_moq_node::PeerDirectory;
use holochain_zome_types::capability::GrantZomeCallCapabilityGrant;
use holochain_zome_types::prelude::{
    GrantConstraint, GrantZomeCallCapabilityPayload, GrantedFunctions, ZomeCallGrant,
};

const HELPER: &str = env!("CARGO_BIN_EXE_holochain-moq-conductor");
const APP_ID: &str = "helper-test";
const PASSPHRASE: &[u8] = b"correct horse";
/// Tells a copy of this test program to do its part, on the data in this directory.
const CHILD: &str = "MOQ_CONDUCTOR_TEST_CHILD";
/// The first start compiles the DNA, unoptimized.
const START_LIMIT: Duration = Duration::from_secs(300);

/// Holochain data with the directory app and one leftover credential for everything, as the official
/// programs and our older versions leave it behind.
struct Data {
    dir: tempfile::TempDir,
    admin_port: u16,
}

impl Data {
    fn create() -> Self {
        let dir = tempfile::tempdir().unwrap();
        // Free now, and not used by anything else in this test.
        let admin_port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut config = ConductorConfig {
            data_root_path: Some(dir.path().to_path_buf().into()),
            keystore: KeystoreConfig::LairServerInProc { lair_root: None },
            admin_interfaces: Some(vec![AdminInterfaceConfig {
                driver: InterfaceDriver::Websocket {
                    port: admin_port,
                    danger_bind_addr: None,
                    allowed_origins: AllowedOrigins::Any,
                },
            }]),
            ..Default::default()
        };
        // Nobody to talk to: these tests need no network.
        config.network.bootstrap_url = url2::Url2::parse("https://localhost:1/");
        config.network.relay_url = url2::Url2::parse("https://localhost:1/");
        std::fs::write(
            config_path(dir.path()),
            yaml_serde::to_string(&config).unwrap(),
        )
        .unwrap();

        // In a process of its own, because Holochain keeps the keystore locked until its process ends.
        run_child("child_prepares_data", dir.path()).wait().unwrap();
        assert!(done_path(dir.path()).exists(), "preparing the data failed");
        Self { dir, admin_port }
    }

    async fn start(&self, passphrase: &[u8]) -> Result<ConductorProcess, ConductorError> {
        start_helper(self.dir.path(), passphrase).await
    }
}

fn config_path(dir: &Path) -> PathBuf {
    dir.join("conductor-config.yaml")
}

fn done_path(dir: &Path) -> PathBuf {
    dir.join("child-done")
}

async fn start_helper(dir: &Path, passphrase: &[u8]) -> Result<ConductorProcess, ConductorError> {
    let app_ids = [APP_ID.to_string()];
    tokio::time::timeout(
        START_LIMIT,
        ConductorProcess::start(Path::new(HELPER), &config_path(dir), &app_ids, passphrase),
    )
    .await
    .expect("the helper answers in time")
}

fn run_child(test: &str, dir: &Path) -> std::process::Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--test-threads=1", "--nocapture"])
        .env(CHILD, dir)
        .spawn()
        .unwrap()
}

/// Runs a child's part with enough stack for unoptimized Holochain code. Does nothing in the normal
/// test run.
fn as_child<F>(part: impl FnOnce(PathBuf) -> F + Send + 'static)
where
    F: Future<Output = ()> + 'static,
{
    let Some(dir) = std::env::var_os(CHILD) else {
        return;
    };
    const STACK_BYTES: usize = 8 * 1024 * 1024;
    std::thread::Builder::new()
        .stack_size(STACK_BYTES)
        .spawn(move || {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(STACK_BYTES)
                .build()
                .unwrap()
                .block_on(part(dir.into()))
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn child_prepares_data() {
    as_child(|dir| async move {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let config = ConductorConfig {
            // Not needed here, so that the test can also see that nobody else opened it.
            admin_interfaces: None,
            ..ConductorConfig::load_yaml(&config_path(&dir)).unwrap()
        };
        let passphrase = sodoken::LockedArray::from(PASSPHRASE.to_vec());
        let conductor = Conductor::builder()
            .config(config)
            .passphrase(Some(Arc::new(Mutex::new(passphrase))))
            .no_print_setup()
            .build()
            .await
            .unwrap();
        let api = &AdminInterfaceApi::new(conductor.clone());
        let admin = |request| async move { api.handle_request(Ok(request)).await.unwrap() };

        let happ = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dna/workdir/moq_directory.happ");
        let installed = admin(AdminRequest::InstallApp(Box::new(InstallAppPayload {
            source: AppBundleSource::Path(happ),
            agent_key: None,
            installed_app_id: Some(APP_ID.into()),
            network_seed: None,
            roles_settings: None,
            ignore_genesis_failure: false,
            restore_from_dht: false,
        })))
        .await;
        assert!(
            matches!(installed, AdminResponse::AppInstalled(_)),
            "{installed:?}"
        );
        let enabled = admin(AdminRequest::EnableApp {
            installed_app_id: APP_ID.into(),
        })
        .await;
        assert!(
            matches!(enabled, AdminResponse::AppEnabled(_)),
            "{enabled:?}"
        );
        let AdminResponse::CellIdsListed(cells) = admin(AdminRequest::ListCellIds).await else {
            panic!("no cell ids");
        };
        let granted = admin(AdminRequest::GrantZomeCallCapability(Box::new(
            GrantZomeCallCapabilityPayload {
                cell_id: cells[0].clone(),
                cap_grant: GrantZomeCallCapabilityGrant {
                    tag: "zome-call-signing-key".into(),
                    constraint: GrantConstraint::Unrestricted,
                    grant: ZomeCallGrant {
                        functions: GrantedFunctions::All,
                    },
                },
            },
        )))
        .await;
        assert!(
            matches!(granted, AdminResponse::ZomeCallCapabilityGranted(_)),
            "{granted:?}"
        );
        // An error while shutting down does not matter here, so it is not checked.
        let _ = conductor.shutdown().await;
        std::fs::write(done_path(&dir), "").unwrap();
    });
}

/// Starts the helper as the application does, and waits to be killed.
#[test]
fn child_uses_the_helper() {
    as_child(|dir| async move {
        let _helper = start_helper(&dir, PASSPHRASE).await.unwrap();
        std::fs::write(done_path(&dir), "").unwrap();
        std::future::pending::<()>().await
    });
}

async fn active_grants(helper: &ConductorProcess) -> usize {
    let listed = helper
        .request(&AdminRequest::ListCapabilityGrants {
            installed_app_id: APP_ID.into(),
            include_revoked: false,
        })
        .await
        .unwrap();
    let AdminResponse::CapabilityGrantsInfo(info) = listed else {
        panic!("{listed:?}");
    };
    info.0.iter().map(|(_, grants)| grants.len()).sum()
}

#[tokio::test(flavor = "multi_thread")]
async fn holochain_runs_for_the_application_only() {
    let data = Data::create();

    let refused = data.start(b"wrong").await;
    assert!(
        matches!(refused, Err(ConductorError::NotStarted(_))),
        "{refused:?}"
    );

    let helper = data.start(PASSPHRASE).await.unwrap();
    assert!(
        TcpStream::connect((Ipv4Addr::LOCALHOST, data.admin_port)).is_err(),
        "the configured admin port must stay closed"
    );
    assert_eq!(active_grants(&helper).await, 0, "the leftover is cancelled");

    // Requests outside the list are refused and leave the channel usable.
    let refused = helper.request(&AdminRequest::ListDnas).await.unwrap();
    assert!(matches!(refused, AdminResponse::Error(_)), "{refused:?}");

    // The normal way to call the app still works, with a token.
    let attached = helper
        .request(&AdminRequest::AttachAppInterface {
            port: None,
            danger_bind_addr: None,
            allowed_origins: AllowedOrigins::Any,
            installed_app_id: Some(APP_ID.into()),
        })
        .await
        .unwrap();
    let AdminResponse::AppInterfaceAttached { port } = attached else {
        panic!("{attached:?}");
    };
    let issued = helper
        .request(&AdminRequest::IssueAppAuthenticationToken(
            APP_ID.to_string().into(),
        ))
        .await
        .unwrap();
    let AdminResponse::AppAuthenticationTokenIssued(issued) = issued else {
        panic!("{issued:?}");
    };
    let app = AppWebsocket::connect(
        (Ipv4Addr::LOCALHOST, port),
        issued.token,
        ClientAgentSigner::default().into(),
        None,
    )
    .await
    .unwrap();
    assert_eq!(app.cached_app_info().installed_app_id, APP_ID);

    #[cfg(target_os = "linux")]
    assert_protected(helper.id().unwrap());

    let second = data.start(PASSPHRASE).await;
    assert!(
        matches!(second, Err(ConductorError::NotStarted(_))),
        "one program at a time: {second:?}"
    );

    let status = helper.stop().await.unwrap();
    assert!(status.success(), "{status}");

    // The data stays usable.
    data.start(PASSPHRASE).await.unwrap().stop().await.unwrap();
}

/// Another program of the same user must not get at the channel or the memory.
#[cfg(target_os = "linux")]
fn assert_protected(pid: u32) {
    // SAFETY: no arguments, cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root may read every process");
        return;
    }
    // Our own process shows that the check can fail.
    assert!(std::fs::read_dir("/proc/self/fd").is_ok());
    for file in ["fd", "mem"] {
        let path = format!("/proc/{pid}/{file}");
        let opened = match file {
            "fd" => std::fs::read_dir(&path).map(|_| ()),
            _ => std::fs::File::open(&path).map(|_| ()),
        };
        assert_eq!(
            opened.unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied,
            "{path}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_helper_ends_when_the_application_is_killed() {
    let data = Data::create();
    let done = done_path(data.dir.path());
    std::fs::remove_file(&done).unwrap();

    let mut application = run_child("child_uses_the_helper", data.dir.path());
    let deadline = Instant::now() + START_LIMIT;
    while !done.exists() {
        assert!(Instant::now() < deadline, "the application did not start");
        assert!(application.try_wait().unwrap().is_none(), "it has exited");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        data.start(PASSPHRASE).await.is_err(),
        "the first helper is still using the data"
    );
    application.kill().unwrap();
    application.wait().unwrap();

    // The data becomes free only when that helper has exited.
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match data.start(PASSPHRASE).await {
            Ok(helper) => {
                helper.stop().await.unwrap();
                break;
            }
            Err(e) => assert!(Instant::now() < deadline, "still in use: {e}"),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// The way the applications use it: every connection, credential and cleanup without an admin port.
#[tokio::test(flavor = "multi_thread")]
async fn the_bridge_works_through_the_helper() {
    let data = Data::create();
    let helper = Arc::new(data.start(PASSPHRASE).await.unwrap());
    let admin = Admin::Helper(helper.clone());

    let directory = HolochainPeerDirectory::connect(BridgeConfig::new(admin.clone(), APP_ID))
        .await
        .unwrap();
    assert!(directory.list_streams().await.unwrap().is_empty());
    directory.prepare_signing().await.unwrap();
    assert_eq!(active_grants(&helper).await, 2, "reading and signing");

    directory.close().await.unwrap();
    assert_eq!(active_grants(&helper).await, 0);

    admin.stop().await;
    let after = helper.request(&AdminRequest::ListAppInterfaces).await;
    assert!(matches!(after, Err(ConductorError::Stopped)), "{after:?}");
    // Holochain has really ended: its data is free at once.
    data.start(PASSPHRASE).await.unwrap().stop().await.unwrap();
}
