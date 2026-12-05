//! NF-1: the owned QUIC/WebTransport wrapper through its public API (real loopback QUIC, synthetic certs).
//! Module-internal behaviour (resumption, 0-RTT, second CONNECT, deadline, flood) is covered by the
//! unit tests in `src/quic_transport.rs`.

use holochain_moq_protocol::TransportIdentity;
use holochain_moq_realtime::{
    certs,
    quic_transport::{ClientEndpoint, PreAdmissionLimits, ServerEndpoint, TransportMode},
    PinnedFingerprintVerifier,
};
use std::net::SocketAddr;
use url::Url;

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

fn server(tag: &str) -> (ServerEndpoint, TransportIdentity) {
    let dir = std::env::temp_dir().join(format!("nf1-it-{tag}-{}", std::process::id()));
    let (c, k, id) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let s = ServerEndpoint::bind(loopback(), &c, &k, PreAdmissionLimits::default()).unwrap();
    assert_eq!(s.identity(), &id);
    (s, id)
}

fn url(addr: SocketAddr, scheme: &str) -> Url {
    Url::parse(&format!("{scheme}://127.0.0.1:{}", addr.port())).unwrap()
}

#[tokio::test]
async fn both_modes_connect_and_exporters_agree() {
    let (mut srv, id) = server("modes");
    let client = ClientEndpoint::new_pinned(id).unwrap();
    let mut seen = Vec::new();
    for (scheme, mode, protocol) in [
        ("https", TransportMode::WebTransport, Some("moqt-16")),
        ("moqt", TransportMode::RawQuic, None),
    ] {
        let u = url(srv.local_addr(), scheme);
        let (pc, acc) = tokio::join!(client.connect(&u), srv.accept());
        let (pc, acc) = (pc.unwrap(), acc.unwrap());
        assert_eq!(pc.transport, mode);
        assert_eq!(acc.transport, mode);
        assert_eq!(pc.binding.exporter, acc.binding.exporter);
        assert_eq!(pc.verified_peer.identity(), &id);
        assert_eq!(pc.legacy_conn_id, acc.legacy_conn_id);
        if protocol.is_some() {
            assert_eq!(pc.session.protocol(), protocol);
            assert_eq!(acc.session.protocol(), protocol);
        }
        seen.push((pc, acc));
    }
    // Different connections (and modes) never share an exporter.
    assert_ne!(seen[0].0.binding.exporter, seen[1].0.binding.exporter);
}

#[tokio::test]
async fn wrong_pin_is_refused_on_every_connection() {
    let (srv, id) = server("pin");
    let mut wrong = id;
    wrong.fingerprint[0] ^= 0xFF;
    let client = ClientEndpoint::new_pinned(wrong).unwrap();
    let u = url(srv.local_addr(), "https");
    for _ in 0..3 {
        assert!(
            client.connect(&u).await.is_err(),
            "a wrong pin must fail every time"
        );
    }
    // A client pinned correctly still works against the same server.
    let ok = ClientEndpoint::new_pinned(id).unwrap();
    let mut srv = srv;
    let (pc, acc) = tokio::join!(ok.connect(&u), srv.accept());
    pc.unwrap();
    acc.unwrap();
    // Unused import guard for the verifier type that the pin is built on.
    let _ = std::any::type_name::<PinnedFingerprintVerifier>();
}

/// Child half of `sslkeylogfile_is_ignored`: runs only when re-executed by the parent.
#[tokio::test]
async fn keylog_child() {
    if std::env::var_os("NF1_KEYLOG_CHILD").is_none() {
        return;
    }
    let (mut srv, id) = server("keylog-child");
    let client = ClientEndpoint::new_pinned(id).unwrap();
    for scheme in ["https", "moqt"] {
        let u = url(srv.local_addr(), scheme);
        let (pc, acc) = tokio::join!(client.connect(&u), srv.accept());
        pc.unwrap();
        acc.unwrap();
    }
    println!("NF1_KEYLOG_CHILD_DONE");
}

#[test]
fn sslkeylogfile_is_ignored() {
    let path = std::env::temp_dir().join(format!("nf1-sslkeylog-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "keylog_child", "--nocapture", "--test-threads=1"])
        .env("NF1_KEYLOG_CHILD", "1")
        .env("SSLKEYLOGFILE", &path)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "child failed: {stdout}");
    assert!(
        stdout.contains("NF1_KEYLOG_CHILD_DONE"),
        "child did not run: {stdout}"
    );
    assert!(
        !path.exists(),
        "SSLKEYLOGFILE must never be written by the wrapper (client or server)"
    );
}
