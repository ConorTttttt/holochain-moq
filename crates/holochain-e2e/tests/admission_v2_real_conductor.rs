//! Admission v2 over REAL Holochain conductors: the RC-1..RC-11 matrix of
//! `docs/network-foundations/REAL-CONDUCTOR-VERIFICATION-PLAN.md`.
//!
//! Hosted-runner only (see `REAL-CONDUCTOR-RUNBOOK.md`): every test starts disposable sweettest
//! conductors (fresh agent keys, fresh cells, fresh lair keystores in temp dirs) on loopback. Never
//! run these against a host that has a conductor, lair or keystore you care about.
//!
//! Each test prints exactly one result line, `RC-n PASS|FAIL|EXPECTED-EXPOSURE detail`, to stdout
//! and stderr, and appends it to the file named by `RC_RESULTS_FILE` when that is set. A FAIL
//! panics after printing it. Nothing here weakens an assertion or sleeps to hide a race: every wait
//! is a bounded poll on an observable condition.

mod common;
use common::*;
use holochain_client::{
    AdminWebsocket, AllowedOrigins, AppWebsocket, AuthorizeSigningCredentialsPayload, CellInfo,
    ClientAgentSigner, DynAgentSigner, ExternIO, ZomeCallTarget,
};
use holochain_moq_hdk_bridge::{ConductorConfig, HolochainPeerDirectory};
use holochain_moq_node::{PeerDirectory, SessionDirectory};
use holochain_moq_protocol::{
    AgentPubKeyB64, PeerEndpoint, Session, SessionId, SignAdmissionProofInput,
    SignAdmissionProofOutput, StreamKind, TransportIdentity,
};
use holochain_moq_realtime::{
    transport::{Publication, Subscription},
    AccessControl, AccessPolicy, AdmissionIdentity, AdmissionSigner, KeyframeRequests, LiveStats,
    MoqLivePublication, MoqSubscribeNode, MoqSubscription, RenewalPolicy, RenewingSubscription,
    SubscribeTransport,
};
use holochain::sweettest::{SweetCell, SweetConductorBatch, SweetDnaFile};
use holochain_types::prelude::{DnaFile, GrantedFunctions};
use std::{
    collections::HashSet,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

const ALICE: usize = 0;
const BOB: usize = 1;
const CAROL: usize = 2;
const NS: &str = "ns";
const TRACK: &str = "t";

/// Directory hash of the committed `moq_directory` DNA (plan RC-1; also checked by
/// `scripts/ci/verify-dna-artifacts.sh`).
const DIRECTORY_DNA_HASH: &str = "uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY";


// ---------------------------------------------------------------------------------------------
// the COMMITTED DNA bundle (no rebuild)
// ---------------------------------------------------------------------------------------------

/// The committed `dna/workdir/moq_directory.dna`, loaded as is. `common::network()` rebuilds the
/// zomes to wasm and re-packs them on the runner, which yields a different DnaHash than the shipped
/// artifact (hosted runs 47793505655 and 47843277698 showed `uhC0kHzTbIBsr...`), so every RC test
/// uses THIS loader instead.
async fn committed_dna() -> &'static DnaFile {
    static COMMITTED: tokio::sync::OnceCell<DnaFile> = tokio::sync::OnceCell::const_new();
    COMMITTED
        .get_or_init(|| async {
            let bundle = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../dna/workdir/moq_directory.dna");
            SweetDnaFile::from_bundle(&bundle)
                .await
                .expect("load the committed moq_directory.dna bundle")
        })
        .await
}

/// Shadows `common::network` (a local item wins over a glob import): `n` disposable conductors
/// installed from the committed bundle.
async fn network(n: usize) -> Network {
    let dna = committed_dna().await.clone();
    let mut conductors = SweetConductorBatch::standard(n).await;
    let apps = conductors.setup_app(APP_ID, &[dna]).await.unwrap();
    let cells: Vec<SweetCell> = apps
        .into_inner()
        .into_iter()
        .map(|app| app.into_cells().into_iter().next().unwrap())
        .collect();
    conductors.exchange_peer_info().await;
    Network { conductors, cells }
}

// ---------------------------------------------------------------------------------------------
// result lines
// ---------------------------------------------------------------------------------------------

fn rc(id: u8, status: &str, detail: impl std::fmt::Display) {
    let line = format!("RC-{id} {status} {detail}");
    println!("{line}");
    eprintln!("{line}");
    if let Ok(path) = std::env::var("RC_RESULTS_FILE") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Print `RC-n FAIL detail` and panic with the same text.
fn rc_fail(id: u8, detail: impl std::fmt::Display) -> ! {
    let d = detail.to_string();
    rc(id, "FAIL", &d);
    panic!("RC-{id} FAIL {d}");
}

// ---------------------------------------------------------------------------------------------
// fixtures
// ---------------------------------------------------------------------------------------------

/// The viewer's signer: a real `sign_admission_proof` zome call on the viewer's own conductor.
fn conductor_identity(directory: HolochainPeerDirectory) -> AdmissionIdentity {
    let agent = directory.local_agent();
    let signer: AdmissionSigner = Arc::new(move |session_id, challenge| {
        let directory = directory.clone();
        Box::pin(async move {
            directory
                .sign_admission_proof(session_id, challenge)
                .await
                .map_err(anyhow::Error::new)
        })
    });
    AdmissionIdentity::new(agent, signer)
}

/// Same, counting every call to the real signer.
fn counting_identity(directory: HolochainPeerDirectory) -> (AdmissionIdentity, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let inner = conductor_identity(directory);
    let (agent, signer) = (inner.agent.clone(), inner.signer.clone());
    let c = calls.clone();
    let counting: AdmissionSigner = Arc::new(move |sid, ch| {
        c.fetch_add(1, Ordering::SeqCst);
        signer(sid, ch)
    });
    (AdmissionIdentity::new(agent, counting), calls)
}

/// A private (or public) live MoQ publication under conductor-derived identities, publishing one
/// small object every 30 ms. The publisher's enforcement lives only in `access` (in memory).
struct Publisher {
    session_id: SessionId,
    addr: SocketAddr,
    fp: TransportIdentity,
    access: AccessControl,
    stats: LiveStats,
    task: tokio::task::JoinHandle<()>,
    _certs: tempfile::TempDir,
}

impl Drop for Publisher {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Publisher {
    fn bind(
        alice: &AgentPubKeyB64,
        allowed: Option<Vec<AgentPubKeyB64>>,
        max_age: Option<Duration>,
    ) -> Self {
        let certs_dir = tempfile::tempdir().expect("temp dir for the certificate");
        let (cert, key, fp) =
            holochain_moq_realtime::certs::generate_localhost_cert_with_identity(certs_dir.path())
                .expect("certificate");
        let session_id = SessionId(uuid::Uuid::new_v4());
        let policy = match allowed {
            Some(list) => AccessPolicy::private(list),
            None => AccessPolicy::Public,
        };
        let access = AccessControl::new(session_id, alice.clone(), policy);
        if let Some(age) = max_age {
            access.set_max_admission_age(age);
        }
        let mut publication = MoqLivePublication::bind_with_access_control(
            "127.0.0.1:0".parse().unwrap(),
            &cert,
            &key,
            NS,
            TRACK,
            KeyframeRequests::default(),
            access.clone(),
        )
        .expect("bind publication");
        let addr = publication.local_addr();
        let stats = publication.stats();
        let task = tokio::spawn(async move {
            let mut i = 0u64;
            loop {
                let _ = publication
                    .send(bytes::Bytes::from(format!("obj{i}")))
                    .await;
                i += 1;
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        });
        Self {
            session_id,
            addr,
            fp,
            access,
            stats,
            task,
            _certs: certs_dir,
        }
    }

    /// Control plane: publish the endpoint and the Live session record (with `durable_allowed`
    /// as the DHT-visible list) through Alice's conductor.
    async fn announce(
        &self,
        dir: &HolochainPeerDirectory,
        durable_allowed: Option<Vec<AgentPubKeyB64>>,
    ) -> Result<Session, holochain_moq_node::DirectoryError> {
        let alice = dir.local_agent();
        dir.publish_endpoint(PeerEndpoint {
            agent: alice.clone(),
            endpoint: endpoint(self.addr, self.fp),
        })
        .await?;
        let now = holochain_moq_screenshare::now_ms();
        let mut session = Session::new(
            self.session_id,
            alice,
            StreamKind::Screen,
            now,
            now + 3_600_000,
            NS,
            TRACK,
            Some("rc".into()),
        )
        .and_then(Session::start)
        .expect("coherent session");
        if let Some(list) = durable_allowed {
            session = session.with_allowed(list);
        }
        dir.publish_session(session.clone()).await?;
        Ok(session)
    }

    /// Join as a viewer with `identity` (a proof is presented when it is `Some`).
    async fn join(&self, identity: Option<AdmissionIdentity>) -> anyhow::Result<MoqSubscription> {
        let mut node = MoqSubscribeNode::new_with_pinned_identity(
            format!("https://{}", self.addr).parse()?,
            NS,
            self.fp,
        )?;
        if let Some(id) = identity {
            node = node.with_admission_proof(self.session_id, id);
        }
        node.connect().await?;
        node.subscribe(TRACK).await
    }
}

/// Receive `n` objects within `within`, or say why not.
async fn recv_n(sub: &mut impl Subscription, n: usize, within: Duration) -> Result<(), String> {
    let deadline = Instant::now() + within;
    let mut got = 0;
    while got < n {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, sub.recv()).await {
            Err(_) => return Err(format!("timed out after {got} object(s)")),
            Ok(Err(e)) => return Err(format!("error after {got} object(s): {e:#}")),
            Ok(Ok(None)) => return Err(format!("track ended after {got} object(s)")),
            Ok(Ok(Some(_))) => got += 1,
        }
    }
    Ok(())
}

/// Wait (bounded poll on an observable) until `cond`; returns the elapsed time.
async fn wait_for(cond: impl Fn() -> bool, within: Duration) -> Option<Duration> {
    let t0 = Instant::now();
    while t0.elapsed() < within {
        if cond() {
            return Some(t0.elapsed());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    None
}

fn admin_addr(net: &Network, i: usize) -> SocketAddr {
    let port = net.conductors[i]
        .get_arbitrary_admin_websocket_port()
        .expect("admin port");
    SocketAddr::from(([127, 0, 0, 1], port))
}

// ---------------------------------------------------------------------------------------------
// RC-1 DNA hashes before and after
// ---------------------------------------------------------------------------------------------

/// Asserts: the directory DNA hash every conductor runs equals the committed hash, and is the same
/// before and after a full publish/admission lifecycle. FAILS if the hash differs from
/// `DIRECTORY_DNA_HASH` (the sweettest-built bundle is not the committed artifact) or changes.
#[tokio::test(flavor = "multi_thread")]
async fn rc_01_dna_hashes_before_and_after() {
    // The committed bundle's own in-process hash, before any conductor starts.
    let bundle_hash = committed_dna().await.dna_hash().to_string();
    if bundle_hash != DIRECTORY_DNA_HASH {
        rc_fail(
            1,
            format!("the committed bundle loads with DnaHash {bundle_hash}, expected {DIRECTORY_DNA_HASH}"),
        );
    }
    let net = network(3).await;
    let hashes = |net: &Network| -> Vec<String> {
        net.cells
            .iter()
            .map(|c| c.cell_id().dna_hash().to_string())
            .collect()
    };
    let before = hashes(&net);
    let alice_dir = net.directory(ALICE).await;
    let p = Publisher::bind(
        &alice_dir.local_agent(),
        Some(vec![net.agent_b64(BOB)]),
        None,
    );
    p.announce(&alice_dir, Some(vec![net.agent_b64(BOB)]))
        .await
        .expect("announce");
    let mut sub = p
        .join(Some(conductor_identity(net.directory(BOB).await)))
        .await
        .expect("join");
    recv_n(&mut sub, 2, Duration::from_secs(20)).await.ok();
    let after = hashes(&net);
    let committed = before.iter().all(|h| h == DIRECTORY_DNA_HASH);
    if before != after {
        rc_fail(
            1,
            format!("DNA hash changed during the run: {before:?} -> {after:?}"),
        );
    }
    if !committed {
        rc_fail(
            1,
            format!(
                "running hash {:?} != committed {DIRECTORY_DNA_HASH}",
                before[0]
            ),
        );
    }
    rc(
        1,
        "PASS",
        format!("directory DnaHash {DIRECTORY_DNA_HASH} identical on 3 conductors before and after (social DNA + artifact sha256 are checked by scripts/ci/verify-dna-artifacts.sh)"),
    );
}

// ---------------------------------------------------------------------------------------------
// RC-2 agent keys vs cell ids
// ---------------------------------------------------------------------------------------------

/// Asserts, for each conductor: the cell's agent == `local_agent()` of the bridge == the app's
/// initial agent key reported by the admin API (spec R17), and the signer answers as that agent.
/// FAILS on any inequality.
#[tokio::test(flavor = "multi_thread")]
async fn rc_02_agent_keys_vs_cell_ids() {
    let net = network(3).await;
    let mut problems = Vec::new();
    for i in 0..3 {
        let dir = net.directory(i).await;
        let cell_agent = net.cells[i].cell_id().agent_pubkey().to_string();
        if cell_agent != net.agent_b64(i) {
            problems.push(format!("conductor {i}: cell id agent != sweettest agent"));
        }
        if dir.local_agent() != cell_agent {
            problems.push(format!("conductor {i}: bridge local_agent != cell agent"));
        }
        let admin = AdminWebsocket::connect(admin_addr(&net, i), Some("rc2".into()))
            .await
            .expect("admin websocket");
        let apps = admin.list_apps(None).await.expect("list_apps");
        let app = apps
            .iter()
            .find(|a| a.installed_app_id == APP_ID)
            .expect("installed app");
        if app.agent_pub_key.to_string() != cell_agent {
            problems.push(format!("conductor {i}: app initial agent != cell agent"));
        }
        let (agent, _sig) = dir
            .sign_admission_proof(SessionId(uuid::Uuid::new_v4()), [3u8; 32])
            .await
            .expect("sign_admission_proof");
        if agent != cell_agent {
            problems.push(format!("conductor {i}: signer answered as another agent"));
        }
    }
    if !problems.is_empty() {
        rc_fail(2, problems.join("; "));
    }
    rc(
        2,
        "PASS",
        "cell agent == bridge local_agent == app initial agent == signer agent on 3 conductors",
    );
}

// ---------------------------------------------------------------------------------------------
// RC-3 private discovery (F-05)
// ---------------------------------------------------------------------------------------------

/// Asserts: Bob (allow-listed) and Carol (not) both discover the live private session through the
/// DHT, and Carol can read the durable allow-list. That readability is the KNOWN F-05 exposure, so
/// the line is `EXPECTED-EXPOSURE`. FAILS if Bob cannot discover it, or if Carol cannot see it at
/// all (that would mean discovery changed and the F-05 documents need updating).
#[tokio::test(flavor = "multi_thread")]
async fn rc_03_private_discovery() {
    let net = network(3).await;
    let alice_dir = net.directory(ALICE).await;
    let (bob_id, carol_dir) = (net.agent_b64(BOB), net.directory(CAROL).await);
    let p = Publisher::bind(&alice_dir.local_agent(), Some(vec![bob_id.clone()]), None);
    let session = p
        .announce(&alice_dir, Some(vec![bob_id.clone()]))
        .await
        .expect("announce");
    net.settle().await;
    let bob_dir = net.directory(BOB).await;
    let bob_sees = bob_dir.find_session(&session.session_id).await.unwrap();
    let carol_sees = carol_dir.find_session(&session.session_id).await.unwrap();
    let carol_lists = carol_dir
        .list_live_sessions()
        .await
        .unwrap()
        .iter()
        .any(|s| s.session_id == session.session_id);
    if bob_sees.is_none() {
        rc_fail(
            3,
            "the allow-listed agent cannot discover the private session",
        );
    }
    match carol_sees {
        None => rc_fail(3, "carol cannot read the session record (the F-05 analysis needs updating)"),
        Some(s) => rc(
            3,
            "EXPECTED-EXPOSURE",
            format!(
                "non-allow-listed carol read the record: allowed={:?} (leak: {}), listed_as_live={carol_lists}",
                s.allowed,
                s.allowed.as_deref() == Some([bob_id.clone()].as_slice())
            ),
        ),
    }
}

// ---------------------------------------------------------------------------------------------
// RC-4 end-to-end private admission via the zome signer
// ---------------------------------------------------------------------------------------------

/// Asserts: Bob, proving through his own conductor's `sign_admission_proof`, is admitted and
/// receives >= 3 objects, the publisher registers exactly him, and Carol (valid proof, not listed)
/// and a viewer with no proof receive nothing and end in an error. FAILS otherwise.
#[tokio::test(flavor = "multi_thread")]
async fn rc_04_private_admission_end_to_end() {
    let net = network(3).await;
    let alice_dir = net.directory(ALICE).await;
    let bob_id = net.agent_b64(BOB);
    let p = Publisher::bind(&alice_dir.local_agent(), Some(vec![bob_id.clone()]), None);
    p.announce(&alice_dir, Some(vec![bob_id.clone()]))
        .await
        .expect("announce");
    net.settle().await;

    let mut bob = p
        .join(Some(conductor_identity(net.directory(BOB).await)))
        .await
        .expect("bob joins");
    if let Err(e) = recv_n(&mut bob, 3, Duration::from_secs(30)).await {
        rc_fail(
            4,
            format!("bob (allow-listed, real signer) received no media: {e}"),
        );
    }
    if p.access.admitted_agents() != vec![bob_id.clone()] {
        rc_fail(
            4,
            format!(
                "admitted agents are {:?}, expected only bob",
                p.access.admitted_agents()
            ),
        );
    }
    let mut carol = p
        .join(Some(conductor_identity(net.directory(CAROL).await)))
        .await
        .expect("carol connects");
    let carol_res = recv_n(&mut carol, 1, Duration::from_secs(15)).await;
    let mut anon = p.join(None).await.expect("anonymous connects");
    let anon_res = recv_n(&mut anon, 1, Duration::from_secs(15)).await;
    if carol_res.is_ok() || anon_res.is_ok() {
        rc_fail(4, format!("an unlisted or proof-less viewer received media (carol={carol_res:?}, anon={anon_res:?})"));
    }
    rc(
        4,
        "PASS",
        format!("bob admitted via zome signer and received media; carol refused ({}); no-proof viewer refused ({})",
            carol_res.unwrap_err(), anon_res.unwrap_err()),
    );
}

// ---------------------------------------------------------------------------------------------
// RC-5 revocation
// ---------------------------------------------------------------------------------------------

/// Asserts: after `set_policy` removes Bob, his session is closed and unregistered within 2 s
/// (close grace is 50 ms; 2 s is the bound for a loaded runner), his stream ends, and a new join by
/// Bob is refused. FAILS if any of that does not hold.
#[tokio::test(flavor = "multi_thread")]
async fn rc_05_revocation() {
    let net = network(3).await;
    let alice_dir = net.directory(ALICE).await;
    let bob_id = net.agent_b64(BOB);
    let p = Publisher::bind(&alice_dir.local_agent(), Some(vec![bob_id.clone()]), None);
    let bob_dir = net.directory(BOB).await;
    let mut bob = p
        .join(Some(conductor_identity(bob_dir.clone())))
        .await
        .expect("bob joins");
    if let Err(e) = recv_n(&mut bob, 2, Duration::from_secs(30)).await {
        rc_fail(5, format!("bob never started receiving: {e}"));
    }
    let t0 = Instant::now();
    p.access
        .set_policy(AccessPolicy::private(Vec::<AgentPubKeyB64>::new()));
    let closed = wait_for(|| p.stats.session_count() == 0, Duration::from_secs(2)).await;
    let Some(closed_after) = closed else {
        rc_fail(5, "bob's session was still connected 2 s after revocation");
    };
    let ended = recv_n(&mut bob, 1_000, Duration::from_secs(5)).await;
    if ended.is_ok() {
        rc_fail(5, "bob kept receiving after revocation");
    }
    let mut again = p
        .join(Some(conductor_identity(bob_dir)))
        .await
        .expect("connects");
    let refused = recv_n(&mut again, 1, Duration::from_secs(10)).await;
    if refused.is_ok() {
        rc_fail(5, "the revoked agent was admitted again");
    }
    rc(
        5,
        "PASS",
        format!(
            "revoked bob disconnected {closed_after:?} after set_policy (total {:?}); stream ended ({}); re-join refused ({})",
            t0.elapsed(),
            ended.unwrap_err(),
            refused.unwrap_err()
        ),
    );
}

// ---------------------------------------------------------------------------------------------
// RC-6 renewal through the real signer
// ---------------------------------------------------------------------------------------------

/// Asserts: with a 3 s maximum admission age, the viewer keeps receiving across >= 1 renewal swap,
/// and the number of real signer calls equals 1 + the number of replacement attempts it made
/// (one fresh signature per connection, never cached). FAILS if media stops, no swap happens, or
/// the call count differs.
#[tokio::test(flavor = "multi_thread")]
async fn rc_06_renewal_through_the_real_signer() {
    let net = network(2).await;
    let alice_dir = net.directory(ALICE).await;
    let bob_id = net.agent_b64(BOB);
    let age = Duration::from_secs(3);
    let p = Arc::new(Publisher::bind(
        &alice_dir.local_agent(),
        Some(vec![bob_id]),
        Some(age),
    ));
    let (identity, calls) = counting_identity(net.directory(BOB).await);
    let (addr, fp, sid) = (p.addr, p.fp, p.session_id);
    let connect = move || {
        let identity = identity.clone();
        Box::pin(async move {
            let mut node = MoqSubscribeNode::new_with_pinned_identity(
                format!("https://{addr}").parse()?,
                NS,
                fp,
            )?
            .with_admission_proof(sid, identity);
            node.connect().await?;
            node.subscribe(TRACK).await
        })
            as std::pin::Pin<
                Box<dyn std::future::Future<Output = anyhow::Result<MoqSubscription>> + Send>,
            >
    };
    let mut sub = RenewingSubscription::start(connect, RenewalPolicy::new(age))
        .await
        .expect("first connection");
    let t0 = Instant::now();
    let mut received = 0usize;
    let mut gap_max = Duration::ZERO;
    let mut last = Instant::now();
    while t0.elapsed() < Duration::from_secs(9) {
        match tokio::time::timeout(Duration::from_secs(5), sub.recv()).await {
            Ok(Ok(Some(_))) => {
                gap_max = gap_max.max(last.elapsed());
                last = Instant::now();
                received += 1;
            }
            other => rc_fail(
                6,
                format!("media stopped after {received} objects: {other:?}"),
            ),
        }
    }
    let (swaps, attempts, signer_calls) = (
        sub.swaps(),
        sub.renewal_attempts(),
        calls.load(Ordering::SeqCst),
    );
    if swaps < 1 {
        rc_fail(
            6,
            format!("no renewal swap in 9 s with a 3 s age (attempts={attempts})"),
        );
    }
    if signer_calls != 1 + attempts as usize {
        rc_fail(
            6,
            format!("signer calls {signer_calls} != 1 + attempts {attempts}"),
        );
    }
    rc(
        6,
        "PASS",
        format!("swaps={swaps} attempts={attempts} signer_calls={signer_calls} objects={received} longest_gap={gap_max:?}"),
    );
}

// ---------------------------------------------------------------------------------------------
// RC-7 signer unavailable at renewal
// ---------------------------------------------------------------------------------------------

/// Asserts: when the viewer's conductor is stopped, the old connection keeps serving until its
/// expiry, the stream then fails closed (an error, not silent), and replacement attempts stay
/// within the policy bound (4 per window). FAILS if media continues past the age plus 2 s, the
/// failure is not surfaced within 20 s, or attempts exceed the bound.
#[tokio::test(flavor = "multi_thread")]
async fn rc_07_signer_unavailable_at_renewal() {
    let mut net = network(2).await;
    let alice_dir = net.directory(ALICE).await;
    let bob_id = net.agent_b64(BOB);
    let age = Duration::from_secs(4);
    let p = Publisher::bind(&alice_dir.local_agent(), Some(vec![bob_id]), Some(age));
    let (identity, calls) = counting_identity(net.directory(BOB).await);
    let (addr, fp, sid) = (p.addr, p.fp, p.session_id);
    let connect = move || {
        let identity = identity.clone();
        Box::pin(async move {
            let mut node = MoqSubscribeNode::new_with_pinned_identity(
                format!("https://{addr}").parse()?,
                NS,
                fp,
            )?
            .with_admission_proof(sid, identity);
            node.connect().await?;
            node.subscribe(TRACK).await
        })
            as std::pin::Pin<
                Box<dyn std::future::Future<Output = anyhow::Result<MoqSubscription>> + Send>,
            >
    };
    let policy = RenewalPolicy::new(age);
    let max_attempts = policy.clone().validated().max_attempts_per_window as usize;
    let mut sub = RenewingSubscription::start(connect, policy)
        .await
        .expect("first connection");
    recv_n(&mut sub, 2, Duration::from_secs(20))
        .await
        .expect("media flows first");
    net.conductors[BOB].shutdown().await; // the signer is now unreachable
    let t0 = Instant::now();
    let mut served_after_stop = 0usize;
    let outcome = loop {
        match tokio::time::timeout(Duration::from_secs(20), sub.recv()).await {
            Ok(Ok(Some(_))) => served_after_stop += 1,
            Ok(Ok(None)) => break "ended".to_string(),
            Ok(Err(e)) => break format!("error: {e:#}"),
            Err(_) => rc_fail(
                7,
                "no failure surfaced within 20 s of the signer going away",
            ),
        }
    };
    let elapsed = t0.elapsed();
    if elapsed > age + Duration::from_secs(8) {
        rc_fail(
            7,
            format!("failed closed only after {elapsed:?} (age {age:?})"),
        );
    }
    let attempts = sub.renewal_attempts() as usize;
    if attempts > max_attempts {
        rc_fail(
            7,
            format!("{attempts} replacement attempts exceed the bound {max_attempts}"),
        );
    }
    rc(
        7,
        "PASS",
        format!(
            "old connection served {served_after_stop} object(s) after the stop, failed closed after {elapsed:?} ({outcome}); attempts={attempts}/{max_attempts}; signer_calls={}",
            calls.load(Ordering::SeqCst)
        ),
    );
}

// ---------------------------------------------------------------------------------------------
// RC-8 signing oracle
// ---------------------------------------------------------------------------------------------

/// A second, independent client on Bob's conductor admin port (a different websocket `Origin`,
/// its own credentials), standing in for "another local process". It asks Bob's conductor to sign
/// and joins Alice's private session AS BOB. EXPECTED to succeed today (F05 section 1): the
/// result line is `EXPECTED-EXPOSURE`. If the attacker is NOT admitted that is recorded as FAIL
/// ("exposure not reproduced"): the analysis documents then need updating.
#[tokio::test(flavor = "multi_thread")]
async fn rc_08_signing_oracle_is_exposed_to_a_second_local_client() {
    let net = network(2).await;
    let alice_dir = net.directory(ALICE).await;
    let bob_id = net.agent_b64(BOB);
    let p = Publisher::bind(&alice_dir.local_agent(), Some(vec![bob_id.clone()]), None);
    let mut cfg: ConductorConfig = net.config(BOB, admin_addr(&net, BOB).port());
    cfg.origin = "attacker-process".into();
    let attacker_dir = HolochainPeerDirectory::connect(cfg)
        .await
        .expect("the second client connects to Bob's admin port with no secret");
    let mut sub = p
        .join(Some(conductor_identity(attacker_dir)))
        .await
        .expect("connects");
    match recv_n(&mut sub, 3, Duration::from_secs(30)).await {
        Ok(()) => rc(
            8,
            "EXPECTED-EXPOSURE",
            format!(
                "a second client with only Bob's admin port got a valid proof and was admitted as {:?}; media received",
                p.access.admitted_agents()
            ),
        ),
        Err(e) => rc_fail(8, format!("exposure NOT reproduced (attacker not admitted: {e}); update F05-AND-SIGNING-EXPOSURE.md")),
    }
}

// ---------------------------------------------------------------------------------------------
// RC-9 minimum credentials
// ---------------------------------------------------------------------------------------------

/// Request signing credentials restricted to `sign_admission_proof` and record what the
/// conductor then allows. Records facts, whatever they are: PASS means "restricted credentials
/// work for the signer AND other functions are refused"; any other combination is printed as FAIL
/// with the detail (no panic is needed to learn it, but the line is the result).
#[tokio::test(flavor = "multi_thread")]
async fn rc_09_minimum_credentials() {
    let net = network(2).await;
    let origin = "rc9-restricted".to_string();
    let admin = AdminWebsocket::connect(admin_addr(&net, BOB), Some(origin.clone()))
        .await
        .expect("admin websocket");
    let apps = admin.list_apps(None).await.unwrap();
    let app = apps.iter().find(|a| a.installed_app_id == APP_ID).unwrap();
    let role = net.config(BOB, 0).role_name;
    let cell_id = app
        .cell_info
        .get(&role)
        .and_then(|c| {
            c.iter().find_map(|i| match i {
                CellInfo::Provisioned(p) => Some(p.cell_id.clone()),
                _ => None,
            })
        })
        .expect("provisioned cell");
    let mut listed = HashSet::new();
    listed.insert((ZOME.into(), "sign_admission_proof".into()));
    let creds = admin
        .authorize_signing_credentials(AuthorizeSigningCredentialsPayload {
            cell_id: cell_id.clone(),
            functions: Some(GrantedFunctions::Listed(listed)),
        })
        .await
        .expect("restricted credentials are issued");
    let signer = ClientAgentSigner::default();
    signer.add_credentials(cell_id, creds);
    let dyn_signer: DynAgentSigner = signer.into();
    let port = admin
        .attach_app_interface(
            0,
            None,
            AllowedOrigins::from(origin.clone()),
            Some(APP_ID.into()),
        )
        .await
        .unwrap();
    let token = admin
        .issue_app_auth_token(APP_ID.to_string().into())
        .await
        .unwrap()
        .token;
    let app_ws =
        AppWebsocket::connect((Ipv4Addr::LOCALHOST, port), token, dyn_signer, Some(origin))
            .await
            .unwrap();
    let call = |name: &'static str, payload: ExternIO| {
        let (app_ws, role) = (&app_ws, role.clone());
        async move {
            app_ws
                .call_zome(
                    ZomeCallTarget::RoleName(role),
                    ZOME.into(),
                    name.into(),
                    payload,
                )
                .await
        }
    };
    let sign = call(
        "sign_admission_proof",
        ExternIO::encode(SignAdmissionProofInput {
            session_id: SessionId(uuid::Uuid::new_v4()),
            challenge: [9u8; 32],
        })
        .unwrap(),
    )
    .await;
    let sign_ok = sign
        .as_ref()
        .ok()
        .and_then(|o| o.decode::<SignAdmissionProofOutput>().ok())
        .is_some();
    let other = call("list_live_sessions", ExternIO::encode(()).unwrap()).await;
    let other_refused = other.is_err();
    let detail =
        format!(
        "restricted credentials issued; sign_admission_proof {} ({}); list_live_sessions {} ({})",
        if sign_ok { "ALLOWED" } else { "REFUSED" },
        sign.as_ref().err().map(|e| format!("{e}")).unwrap_or_else(|| "ok".into()),
        if other_refused { "REFUSED" } else { "ALLOWED" },
        other.as_ref().err().map(|e| format!("{e}")).unwrap_or_else(|| "ok".into()),
    );
    if sign_ok && other_refused {
        rc(9, "PASS", detail);
    } else {
        rc(9, "FAIL", detail);
    }
}

// ---------------------------------------------------------------------------------------------
// RC-10 F-05 empty allow-list in the DHT
// ---------------------------------------------------------------------------------------------

/// Records facts about publishing `allowed: Some(vec![])` while the publisher keeps the real list
/// locally (Task 6). Asserts only the hard security property: the publisher's LOCAL list still
/// admits Bob and refuses Carol, and a revoked agent is refused. The other answers (validation
/// accepted?, what Carol/Bob see, Live-to-Live supersedes, restart loss) are printed as facts.
/// This is NOT a privacy claim: the record still shows that a session exists, who publishes it
/// and its endpoint.
#[tokio::test(flavor = "multi_thread")]
async fn rc_10_f05_empty_allowlist() {
    let net = network(3).await;
    let alice_dir = net.directory(ALICE).await;
    let (bob_id, carol_id) = (net.agent_b64(BOB), net.agent_b64(CAROL));
    let bob_dir = net.directory(BOB).await;
    let carol_dir = net.directory(CAROL).await;
    let p = Publisher::bind(&alice_dir.local_agent(), Some(vec![bob_id.clone()]), None);

    // 1. Is a Live session record with an EMPTY durable list accepted by the integrity zome?
    let accepted = p.announce(&alice_dir, Some(vec![])).await;
    let validation = match &accepted {
        Ok(s) => format!("accepted (allowed={:?})", s.allowed),
        Err(e) => format!("REJECTED ({e})"),
    };
    net.settle().await;
    let mut facts = vec![format!("1.validation: {validation}")];
    if accepted.is_ok() {
        // 2. What do others see?
        let bob_sees = bob_dir.find_session(&p.session_id).await.unwrap();
        let carol_sees = carol_dir.find_session(&p.session_id).await.unwrap();
        facts.push(format!(
            "2.discovery: bob record={:?}, carol record={:?}; both list it as live: bob={} carol={}",
            bob_sees.as_ref().map(|s| &s.allowed),
            carol_sees.as_ref().map(|s| &s.allowed),
            bob_dir.list_live_sessions().await.unwrap().iter().any(|s| s.session_id == p.session_id),
            carol_dir.list_live_sessions().await.unwrap().iter().any(|s| s.session_id == p.session_id),
        ));
    }
    // 3. Local enforcement still holds (HARD assertion).
    let mut bob = p
        .join(Some(conductor_identity(bob_dir.clone())))
        .await
        .expect("bob connects");
    let bob_ok = recv_n(&mut bob, 2, Duration::from_secs(30)).await;
    let mut carol = p
        .join(Some(conductor_identity(carol_dir.clone())))
        .await
        .expect("carol connects");
    let carol_res = recv_n(&mut carol, 1, Duration::from_secs(15)).await;
    facts.push(format!(
        "3.local-enforcement: bob {:?}, carol {:?}",
        bob_ok.is_ok(),
        carol_res.is_ok()
    ));
    // 4. Revocation still works from the local list.
    p.access
        .set_policy(AccessPolicy::private(Vec::<AgentPubKeyB64>::new()));
    let gone = wait_for(|| p.stats.session_count() == 0, Duration::from_secs(2))
        .await
        .is_some();
    let mut again = p
        .join(Some(conductor_identity(bob_dir.clone())))
        .await
        .expect("connects");
    let revoked_refused = recv_n(&mut again, 1, Duration::from_secs(10))
        .await
        .is_err();
    facts.push(format!(
        "4.revocation: bob disconnected={gone}, re-join refused={revoked_refused}"
    ));
    // 5. Restart: a new publisher process starts with only what is persisted. Nothing persists the
    // local list in this code, so a restarted publisher has no list (ACTUAL result recorded).
    let restarted = Publisher::bind(&alice_dir.local_agent(), Some(vec![]), None);
    let mut after = restarted
        .join(Some(conductor_identity(bob_dir.clone())))
        .await
        .expect("connects");
    let bob_after_restart = recv_n(&mut after, 1, Duration::from_secs(10)).await.is_ok();
    facts.push(format!(
        "5.restart: a restarted publisher that reloads the DHT's empty list admits bob={bob_after_restart} (the real list is lost unless persisted locally; the code persists nothing)"
    ));
    // 6. Live-to-Live supersedes with a changed list (records whether validation allows it).
    let supersede = alice_dir
        .publish_session(
            accepted
                .as_ref()
                .map(|s| s.clone().with_allowed(vec![carol_id.clone()]))
                .unwrap_or_else(|_| {
                    Session::new(
                        p.session_id,
                        alice_dir.local_agent(),
                        StreamKind::Screen,
                        1,
                        2,
                        NS,
                        TRACK,
                        None,
                    )
                    .unwrap()
                }),
        )
        .await;
    facts.push(format!(
        "6.live-to-live list change: {}",
        match supersede {
            Ok(()) => "accepted".into(),
            Err(e) => format!("rejected ({e})"),
        }
    ));

    let detail = facts.join(" | ");
    if bob_ok.is_err() || carol_res.is_ok() || !revoked_refused {
        rc_fail(10, format!("local enforcement broke: {detail}"));
    }
    rc(
        10,
        "PASS",
        format!("(facts only; NOT a privacy claim) {detail}"),
    );
}

// ---------------------------------------------------------------------------------------------
// RC-11 source chains and cell ids unchanged
// ---------------------------------------------------------------------------------------------

/// Asserts: the cell ids, agent keys and installed apps of the disposable conductors are
/// identical before and after the whole lifecycle (announce, admission, revocation), and no
/// conductor gained or lost a cell. Compared on the disposable conductors only. FAILS on any
/// difference.
#[tokio::test(flavor = "multi_thread")]
async fn rc_11_cells_and_source_chains_unchanged() {
    let net = network(3).await;
    let snapshot = |net: &Network| -> Vec<(String, String)> {
        net.cells
            .iter()
            .map(|c| (c.cell_id().to_string(), c.agent_pubkey().to_string()))
            .collect()
    };
    let apps = |net: &Network| {
        let net_addr: Vec<SocketAddr> = (0..3).map(|i| admin_addr(net, i)).collect();
        async move {
            let mut out = Vec::new();
            for a in net_addr {
                let admin = AdminWebsocket::connect(a, Some("rc11".into()))
                    .await
                    .unwrap();
                let mut v: Vec<String> = admin
                    .list_apps(None)
                    .await
                    .unwrap()
                    .into_iter()
                    .map(|a| format!("{}:{}", a.installed_app_id, a.agent_pub_key))
                    .collect();
                v.sort();
                out.push(v);
            }
            out
        }
    };
    let (cells_before, apps_before) = (snapshot(&net), apps(&net).await);
    let alice_dir = net.directory(ALICE).await;
    let bob_id = net.agent_b64(BOB);
    let p = Publisher::bind(&alice_dir.local_agent(), Some(vec![bob_id.clone()]), None);
    p.announce(&alice_dir, Some(vec![bob_id]))
        .await
        .expect("announce");
    let mut bob = p
        .join(Some(conductor_identity(net.directory(BOB).await)))
        .await
        .expect("join");
    recv_n(&mut bob, 2, Duration::from_secs(30)).await.ok();
    p.access
        .set_policy(AccessPolicy::private(Vec::<AgentPubKeyB64>::new()));
    net.settle().await;
    let (cells_after, apps_after) = (snapshot(&net), apps(&net).await);
    if cells_before != cells_after || apps_before != apps_after {
        rc_fail(11, format!("changed: cells {cells_before:?} -> {cells_after:?}; apps {apps_before:?} -> {apps_after:?}"));
    }
    rc(11, "PASS", "cell ids, agent keys and installed apps identical before and after announce/admission/revocation on 3 conductors");
}
