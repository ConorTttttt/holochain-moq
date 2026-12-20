//! NF-0 transport evidence (verification only; no production behaviour is changed).
//!
//! Everything here runs against the REAL pinned stack (moq-native-ietf 0.10.0, quinn
//! 0.11.9, rustls 0.23.45) over real loopback QUIC. Loopback only, synthetic certs.
//! Evidence is printed with `eprintln!` (run with `-- --nocapture`) and asserted.
//!
//! Items covered: (1) ALPN / WebTransport protocol, (3) TLS exporter, (4) resumption and
//! 0-RTT. Items (2), (5), (6) are source-verified; see docs/network-foundations/NF0-VERIFICATION.md.

use holochain_moq_realtime::{certs, PinnedFingerprintVerifier};
use moq_native_ietf::{quic, tls};
use quinn::crypto::rustls::{HandshakeData, QuicClientConfig, QuicServerConfig};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{ClientSessionMemoryCache, ClientSessionStore, Resumption};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use url::Url;

const MOQT_ALPN: &[u8] = b"moqt-16";
const H3_ALPN: &[u8] = b"h3";

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

struct Fixture {
    tls: tls::Config,
    identity: holochain_moq_protocol::TransportIdentity,
}

fn fixture(tag: &str) -> Fixture {
    let dir: PathBuf = std::env::temp_dir().join(format!("nf0-{tag}-{}", std::process::id()));
    let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).expect("cert");
    let args = tls::Args {
        cert: vec![cert],
        key: vec![key],
        // client side: blanket-trust is only used for the moq-native Endpoint tests
        disable_verify: true,
        ..Default::default()
    };
    Fixture {
        tls: args.load().expect("tls load"),
        identity,
    }
}

// ---- (1) ALPN + WebTransport CONNECT protocol via the repo's real quic::Endpoint ----------

#[tokio::test]
async fn alpn_h3_and_webtransport_protocol_moqt16() {
    let fx = fixture("alpn");
    let server_ep =
        quic::Endpoint::new(quic::Config::new(loopback(), None, fx.tls.clone()).unwrap()).unwrap();
    let addr = server_ep.client.local_addr().unwrap();
    let mut server = server_ep.server.expect("server");

    // Repo dial form: https:// => ALPN h3 + WebTransport CONNECT with protocol moqt-16.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        // keep sessions alive by sending them to the test
        while let Some(r) = server.accept().await {
            tx.send(r).ok();
        }
    });
    let client_ep =
        quic::Endpoint::new(quic::Config::new(loopback(), None, fx.tls.clone()).unwrap()).unwrap();
    let url = Url::parse(&format!("https://127.0.0.1:{}", addr.port())).unwrap();
    let (csession, cid, ctransport) = client_ep.client.connect(&url, Some(addr)).await.unwrap();
    let (ssession, info) = rx.recv().await.unwrap();
    eprintln!(
        "[ALPN] https:// dial: client transport={ctransport:?} server transport={:?} \
         client wt protocol={:?} server wt protocol={:?} initial_dcid(client-chosen)={cid} server ConnInfo.id={}",
        info.transport,
        csession.protocol(),
        ssession.protocol(),
        info.id
    );
    assert!(matches!(
        ctransport,
        moq_transport::session::Transport::WebTransport
    ));
    assert!(matches!(
        info.transport,
        moq_transport::session::Transport::WebTransport
    ));
    assert_eq!(csession.protocol(), Some("moqt-16"));
    assert_eq!(ssession.protocol(), Some("moqt-16"));
    // The server-observed original DCID equals the one the CLIENT chose (admission.rs claim is stale).
    assert_eq!(
        cid, info.id,
        "client-chosen initial DCID == server orig_dst_cid"
    );

    // Independent quinn client: observe the negotiated TLS ALPN byte string directly.
    for (alpn, expect_wt) in [(H3_ALPN, true), (MOQT_ALPN, false)] {
        let conn = raw_connect(addr, alpn, &fx).await.expect("raw connect");
        let hd = conn
            .handshake_data()
            .unwrap()
            .downcast::<HandshakeData>()
            .unwrap();
        let got = hd.protocol.clone().unwrap();
        eprintln!(
            "[ALPN] raw quinn client offered {:?} => negotiated {:?} (wt={expect_wt})",
            String::from_utf8_lossy(alpn),
            String::from_utf8_lossy(&got)
        );
        assert_eq!(got, alpn);
        conn.close(0u32.into(), b"done");
    }

    // Raw moqt-16 via the repo's own endpoint (moqt:// scheme). The raw quinn clients above never
    // complete a WebTransport CONNECT, so the server drops them; the next accepted session is ours.
    let url = Url::parse(&format!("moqt://127.0.0.1:{}", addr.port())).unwrap();
    let (rsession, _cid, rtransport) = client_ep.client.connect(&url, Some(addr)).await.unwrap();
    let (_s, rinfo) = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (s, i) = rx.recv().await.unwrap();
            if matches!(i.transport, moq_transport::session::Transport::RawQuic) {
                return (s, i);
            }
        }
    })
    .await
    .expect("raw moqt-16 session accepted");
    eprintln!(
        "[ALPN] moqt:// dial: client transport={rtransport:?} server transport={:?} client url={}",
        rinfo.transport,
        rsession.url()
    );
    assert!(matches!(
        rtransport,
        moq_transport::session::Transport::RawQuic
    ));
}

#[tokio::test]
async fn unsupported_alpn_is_rejected() {
    let fx = fixture("badalpn");
    let server_ep =
        quic::Endpoint::new(quic::Config::new(loopback(), None, fx.tls.clone()).unwrap()).unwrap();
    let addr = server_ep.client.local_addr().unwrap();
    let mut server = server_ep.server.unwrap();
    let _srv = tokio::spawn(async move { while server.accept().await.is_some() {} });
    for bad in [&b"moqt-15"[..], &b"hq-29"[..], &b"moq-00"[..]] {
        let res = raw_connect(addr, bad, &fx).await;
        eprintln!(
            "[ALPN] offered {:?} => {}",
            String::from_utf8_lossy(bad),
            match &res {
                Ok(_) => "CONNECTED (unexpected)".to_string(),
                Err(e) => format!("rejected: {e}"),
            }
        );
        assert!(res.is_err(), "unsupported ALPN must be rejected");
    }
}

// ---- helpers: raw quinn endpoints built from the repo's own rustls configs ------------------

fn pinned_client_cfg(
    fx: &Fixture,
    alpn: &[u8],
    store: Option<Arc<dyn ClientSessionStore>>,
    early_data: bool,
    verify_calls: Arc<AtomicUsize>,
) -> quinn::ClientConfig {
    // Mirrors MoqSubscribeNode::new_with_pinned_identity (subscribe.rs:95-104) + a counting wrapper.
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut c = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(rustls::RootCertStore::empty())
        .with_no_client_auth();
    c.dangerous()
        .set_certificate_verifier(Arc::new(CountingVerifier {
            inner: PinnedFingerprintVerifier::new(fx.identity.clone(), provider),
            calls: verify_calls,
        }));
    if let Some(s) = store {
        c.resumption = Resumption::store(s);
    }
    c.enable_early_data = early_data;
    c.alpn_protocols = vec![alpn.to_vec()];
    quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(c).unwrap()))
}

async fn raw_connect(
    addr: SocketAddr,
    alpn: &[u8],
    fx: &Fixture,
) -> Result<quinn::Connection, Box<dyn std::error::Error>> {
    let cfg = pinned_client_cfg(fx, alpn, None, false, Arc::new(AtomicUsize::new(0)));
    let mut ep = quinn::Endpoint::client(loopback())?;
    ep.set_default_client_config(cfg);
    Ok(tokio::time::timeout(Duration::from_secs(5), ep.connect(addr, "localhost")?).await??)
}

#[derive(Debug)]
struct CountingVerifier {
    inner: PinnedFingerprintVerifier,
    calls: Arc<AtomicUsize>,
}
impl ServerCertVerifier for CountingVerifier {
    fn verify_server_cert(
        &self,
        e: &CertificateDer<'_>,
        i: &[CertificateDer<'_>],
        n: &ServerName<'_>,
        o: &[u8],
        t: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.verify_server_cert(e, i, n, o, t)
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(m, c, d)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// Counts tickets stored/taken, delegating to rustls' real in-memory store.
#[derive(Debug)]
struct CountingStore {
    inner: ClientSessionMemoryCache,
    inserted: AtomicUsize,
    taken_some: AtomicUsize,
    take_calls: AtomicUsize,
}
impl ClientSessionStore for CountingStore {
    fn set_kx_hint(&self, s: ServerName<'static>, g: rustls::NamedGroup) {
        self.inner.set_kx_hint(s, g)
    }
    fn kx_hint(&self, s: &ServerName<'_>) -> Option<rustls::NamedGroup> {
        self.inner.kx_hint(s)
    }
    fn set_tls12_session(
        &self,
        s: ServerName<'static>,
        v: rustls::client::Tls12ClientSessionValue,
    ) {
        self.inner.set_tls12_session(s, v)
    }
    fn tls12_session(&self, s: &ServerName<'_>) -> Option<rustls::client::Tls12ClientSessionValue> {
        self.inner.tls12_session(s)
    }
    fn remove_tls12_session(&self, s: &ServerName<'static>) {
        self.inner.remove_tls12_session(s)
    }
    fn insert_tls13_ticket(
        &self,
        s: ServerName<'static>,
        v: rustls::client::Tls13ClientSessionValue,
    ) {
        self.inserted.fetch_add(1, Ordering::SeqCst);
        eprintln!("[RESUME] insert_tls13_ticket({s:?})");
        self.inner.insert_tls13_ticket(s, v)
    }
    fn take_tls13_ticket(
        &self,
        s: &ServerName<'static>,
    ) -> Option<rustls::client::Tls13ClientSessionValue> {
        self.take_calls.fetch_add(1, Ordering::SeqCst);
        let t = self.inner.take_tls13_ticket(s);
        eprintln!("[RESUME] take_tls13_ticket({s:?}) -> some={}", t.is_some());
        if t.is_some() {
            self.taken_some.fetch_add(1, Ordering::SeqCst);
        }
        t
    }
}

/// Raw quinn server using the repo's own server rustls config (moq-native tls::Args::load), with the
/// ALPN list moq-native sets in Endpoint::new (quic.rs:311-314).
fn raw_server(fx: &Fixture) -> (quinn::Endpoint, SocketAddr, rustls::ServerConfig) {
    let mut s = fx.tls.server.clone().expect("server cfg");
    s.alpn_protocols = vec![H3_ALPN.to_vec(), MOQT_ALPN.to_vec()];
    let snapshot = s.clone();
    let q: QuicServerConfig = s.try_into().unwrap();
    let cfg = quinn::ServerConfig::with_crypto(Arc::new(q));
    let ep = quinn::Endpoint::server(cfg, loopback()).unwrap();
    let addr = ep.local_addr().unwrap();
    (ep, addr, snapshot)
}

fn export(c: &quinn::Connection, label: &[u8], ctx: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    c.export_keying_material(&mut out, label, ctx)
        .expect("export_keying_material");
    out
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Accept `n` connections, hand them to the test, keep endpoint alive.
fn accept_n(
    ep: quinn::Endpoint,
    n: usize,
) -> tokio::sync::mpsc::UnboundedReceiver<quinn::Connection> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        for _ in 0..n {
            let Some(inc) = ep.accept().await else { return };
            let conn = inc.await.expect("server handshake");
            tx.send(conn).ok();
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
    });
    rx
}

// ---- (3) TLS exporter ---------------------------------------------------------------------

#[tokio::test]
async fn tls_exporter_properties() {
    let fx = fixture("exp");
    let (sep, addr, _) = raw_server(&fx);
    let mut srv_rx = accept_n(sep, 2);
    let calls = Arc::new(AtomicUsize::new(0));
    let cfg = pinned_client_cfg(&fx, MOQT_ALPN, None, false, calls);
    let mut cep = quinn::Endpoint::client(loopback()).unwrap();
    cep.set_default_client_config(cfg);

    // Pre-handshake: the API gives no exporter on `Connecting`; the only way to a Connection
    // before completion is into_0rtt(), which must fail for a fresh client (no ticket).
    let connecting = cep.connect(addr, "localhost").unwrap();
    let connecting = match connecting.into_0rtt() {
        Ok(_) => panic!("fresh client unexpectedly offered 0-RTT"),
        Err(c) => {
            eprintln!("[EXPORTER] pre-handshake: into_0rtt() = Err(Connecting) => no Connection (so no exporter) before handshake completion");
            c
        }
    };
    let c1 = connecting.await.unwrap();
    let s1 = srv_rx.recv().await.unwrap();
    let c2 = cep.connect(addr, "localhost").unwrap().await.unwrap();
    let s2 = srv_rx.recv().await.unwrap();

    let l = b"EXPORTER-nf0-label";
    let ctx = b"ctx";
    let (c1x, s1x) = (export(&c1, l, ctx), export(&s1, l, ctx));
    let (c2x, s2x) = (export(&c2, l, ctx), export(&s2, l, ctx));
    eprintln!("[EXPORTER] conn1 client={} server={}", hex(&c1x), hex(&s1x));
    eprintln!("[EXPORTER] conn2 client={} server={}", hex(&c2x), hex(&s2x));
    assert_eq!(c1x, s1x, "both ends of one connection agree");
    assert_eq!(c2x, s2x);
    assert_ne!(
        c1x, c2x,
        "independent connections to the same server differ"
    );
    assert_ne!(c1x, export(&c1, b"EXPORTER-other", ctx), "label separates");
    assert_ne!(c1x, export(&c1, l, b"other-ctx"), "context separates");
    assert_ne!(export(&c1, l, b""), export(&c1, l, b"x"));
    // Deterministic per connection.
    assert_eq!(c1x, export(&c1, l, ctx));
    // Output length is part of the derivation in TLS 1.3 (RFC 8446 7.5): first 16 of a 32 differ from a 16.
    let mut o16 = [0u8; 16];
    c1.export_keying_material(&mut o16, l, ctx).unwrap();
    eprintln!(
        "[EXPORTER] 16-byte output prefix-equals 32-byte output: {}",
        o16 == c1x[..16]
    );
    // Exporter is still usable after close? (closed connection behaviour, informational)
    c1.close(0u32.into(), b"x");
    let mut after = [0u8; 32];
    eprintln!(
        "[EXPORTER] after close: {:?}",
        c1.export_keying_material(&mut after, l, ctx)
            .map(|_| hex(&after))
    );
}

// ---- (4) resumption / 0-RTT ------------------------------------------------------------------

#[tokio::test]
async fn resumption_and_zero_rtt() {
    let fx = fixture("resume");
    let (sep, addr, srv_cfg) = raw_server(&fx);
    eprintln!(
        "[RESUME] repo server rustls cfg: max_early_data_size={} send_tls13_tickets={} ticketer.enabled={} session_storage={:?} versions=TLS13-only(builder)",
        srv_cfg.max_early_data_size,
        srv_cfg.send_tls13_tickets,
        srv_cfg.ticketer.enabled(),
        srv_cfg.session_storage
    );
    eprintln!(
        "[RESUME] repo client rustls cfg (moq-native tls::Args::load): enable_early_data={} resumption={:?}",
        fx.tls.client.enable_early_data, fx.tls.client.resumption
    );
    assert_eq!(
        srv_cfg.max_early_data_size, 0,
        "server never accepts early data"
    );
    assert!(
        !fx.tls.client.enable_early_data,
        "client never sends early data (rustls default)"
    );

    let mut srv_rx = accept_n(sep, 3);
    let store = Arc::new(CountingStore {
        inner: ClientSessionMemoryCache::new(256),
        inserted: AtomicUsize::new(0),
        taken_some: AtomicUsize::new(0),
        take_calls: AtomicUsize::new(0),
    });
    let verify = Arc::new(AtomicUsize::new(0));
    // enable_early_data=true on the client to probe whether the SERVER side would allow 0-RTT.
    let cfg = pinned_client_cfg(&fx, MOQT_ALPN, Some(store.clone()), true, verify.clone());
    let mut cep = quinn::Endpoint::client(loopback()).unwrap();
    cep.set_default_client_config(cfg);

    let c1 = cep.connect(addr, "localhost").unwrap().await.unwrap();
    let s1 = srv_rx.recv().await.unwrap();
    for _ in 0..40 {
        if store.inserted.load(Ordering::SeqCst) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let ins = store.inserted.load(Ordering::SeqCst);
    eprintln!(
        "[RESUME] conn1: verifier_calls={} tickets_inserted={ins}",
        verify.load(Ordering::SeqCst)
    );
    assert_eq!(verify.load(Ordering::SeqCst), 1);
    assert!(
        ins > 0,
        "server issues TLS1.3 session tickets (stateful, in-memory)"
    );

    // Second connection: try 0-RTT first.
    let connecting = cep.connect(addr, "localhost").unwrap();
    let c2 = match connecting.into_0rtt() {
        Ok((c, accepted)) => {
            let ok = accepted.await;
            eprintln!("[RESUME] conn2 into_0rtt()=Ok, 0-RTT accepted={ok}");
            assert!(!ok, "0-RTT must not be accepted by the repo server config");
            c
        }
        Err(connecting) => {
            eprintln!("[RESUME] conn2 into_0rtt()=Err => 0-RTT NOT possible (server ticket max_early_data=0)");
            connecting.await.unwrap()
        }
    };
    let s2 = srv_rx.recv().await.unwrap();
    let resumed = verify.load(Ordering::SeqCst) == 1;
    eprintln!(
        "[RESUME] conn2: verifier_calls_total={} (no cert verification => session RESUMED={resumed}) tickets_taken={}",
        verify.load(Ordering::SeqCst),
        store.taken_some.load(Ordering::SeqCst)
    );
    assert!(
        store.taken_some.load(Ordering::SeqCst) >= 1,
        "client offered a PSK on conn2"
    );
    assert!(
        resumed,
        "conn2 resumed via PSK (no certificate verification)"
    );

    let (l, ctx) = (b"EXPORTER-nf0", b"");
    let (a, b) = (export(&c1, l, ctx), export(&c2, l, ctx));
    eprintln!(
        "[RESUME] exporter conn1={} resumed conn2={}",
        hex(&a),
        hex(&b)
    );
    assert_eq!(b, export(&s2, l, ctx), "resumed conn: both ends agree");
    assert_eq!(a, export(&s1, l, ctx));
    assert_ne!(
        a, b,
        "exporter on a resumed connection differs from the original"
    );
}
