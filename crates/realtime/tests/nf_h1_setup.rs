//! NF-H1: bounded, cancellable client setup with distinct error classes, and a bounded publisher
//! accept. Real loopback QUIC; small and short.

use holochain_moq_protocol::TransportIdentity;
use holochain_moq_realtime::{
    certs,
    quic_transport::{
        establish_moq_client, ClientEndpoint, PreAdmissionLimits, ServerEndpoint, SetupError,
    },
    MoqPublishNode, PublishTransport,
};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use url::Url;

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

fn certs_for(tag: &str) -> (std::path::PathBuf, std::path::PathBuf, TransportIdentity) {
    let dir = std::env::temp_dir().join(format!("nfh1-{tag}-{}", std::process::id()));
    certs::generate_localhost_cert_with_identity(&dir).unwrap()
}

fn url(addr: SocketAddr, scheme: &str) -> Url {
    Url::parse(&format!("{scheme}://127.0.0.1:{}", addr.port())).unwrap()
}

#[tokio::test]
async fn setup_timeout_is_admission_timeout_and_releases_the_connection() {
    for scheme in ["https", "moqt"] {
        let (c, k, id) = certs_for("timeout");
        let mut server =
            ServerEndpoint::bind(loopback(), &c, &k, PreAdmissionLimits::default()).unwrap();
        let client = ClientEndpoint::new_pinned(id).unwrap();
        let u = url(server.local_addr(), scheme);
        // The server completes QUIC (+CONNECT) but never speaks MoQ SETUP.
        let t0 = Instant::now();
        let (res, acc) = tokio::join!(
            establish_moq_client(
                &client,
                &u,
                Duration::from_millis(300),
                std::future::pending()
            ),
            server.accept()
        );
        assert_eq!(res.err(), Some(SetupError::AdmissionTimeout), "{scheme}");
        assert!(t0.elapsed() < Duration::from_secs(3));
        // Local abort closed the connection: the server side sees it go away.
        let acc = acc.unwrap();
        tokio::time::timeout(Duration::from_secs(2), acc.session.closed())
            .await
            .expect("timed-out setup must not leave the connection open");
        drop(acc);
        assert_eq!(server.pending_handshakes(), 0);
    }
}

#[tokio::test]
async fn cancel_during_setup_is_local_cancellation_and_releases_the_connection() {
    let (c, k, id) = certs_for("cancel");
    let mut server =
        ServerEndpoint::bind(loopback(), &c, &k, PreAdmissionLimits::default()).unwrap();
    let client = ClientEndpoint::new_pinned(id).unwrap();
    let u = url(server.local_addr(), "https");
    let cancel = async { tokio::time::sleep(Duration::from_millis(250)).await };
    let (res, acc) = tokio::join!(
        establish_moq_client(&client, &u, Duration::from_secs(30), cancel),
        server.accept()
    );
    assert_eq!(res.err(), Some(SetupError::Cancelled));
    tokio::time::timeout(Duration::from_secs(2), acc.unwrap().session.closed())
        .await
        .expect("cancelled setup must close the connection");
}

#[tokio::test]
async fn cancel_during_transport_connect() {
    // A UDP socket that swallows everything: QUIC can never complete.
    let hole = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let id = TransportIdentity {
        fingerprint: [7; 32],
    };
    let client = ClientEndpoint::new_pinned(id).unwrap();
    let u = url(hole.local_addr().unwrap(), "https");
    let t0 = Instant::now();
    let res = establish_moq_client(
        &client,
        &u,
        Duration::from_secs(30),
        tokio::time::sleep(Duration::from_millis(150)),
    )
    .await;
    assert_eq!(res.err(), Some(SetupError::Cancelled));
    assert!(t0.elapsed() < Duration::from_secs(2));
    // Without a cancel, the connect deadline classifies as a timeout, not as "unavailable".
    let client = client.with_connect_timeout(Duration::from_millis(200));
    let res =
        establish_moq_client(&client, &u, Duration::from_secs(30), std::future::pending()).await;
    assert_eq!(res.err(), Some(SetupError::AdmissionTimeout));
}

#[tokio::test]
async fn wrong_pin_is_pin_mismatch_with_the_node_marker() {
    let (c, k, id) = certs_for("auth");
    let server = ServerEndpoint::bind(loopback(), &c, &k, PreAdmissionLimits::default()).unwrap();
    let mut wrong = id;
    wrong.fingerprint[0] ^= 0xFF;
    let client = ClientEndpoint::new_pinned(wrong).unwrap();
    let res = establish_moq_client(
        &client,
        &url(server.local_addr(), "https"),
        Duration::from_secs(2),
        std::future::pending(),
    )
    .await;
    let err = res.err();
    assert_eq!(err, Some(SetupError::PinMismatch));
    assert!(err
        .unwrap()
        .to_string()
        .contains("transport identity mismatch"));
}

#[tokio::test]
async fn peer_admission_refusal_during_setup_is_auth_rejected() {
    let (c, k, id) = certs_for("refused");
    let mut server =
        ServerEndpoint::bind(loopback(), &c, &k, PreAdmissionLimits::default()).unwrap();
    let client = ClientEndpoint::new_pinned(id).unwrap();
    let u = url(server.local_addr(), "moqt");
    let serve = async {
        let acc = server.accept().await.unwrap();
        acc.closer.close(0x4144, "hm-admission/not-allowed");
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    let (res, _) = tokio::join!(
        establish_moq_client(&client, &u, Duration::from_secs(5), std::future::pending()),
        serve
    );
    assert_eq!(res.err(), Some(SetupError::AuthRejected));
}

#[tokio::test]
async fn pool_exhaustion_is_transport_unavailable() {
    let (c, k, id) = certs_for("pool");
    let limits = PreAdmissionLimits {
        max_preadmission_sessions: 1,
        handshake_deadline: Duration::from_secs(30),
        ..Default::default()
    };
    let mut server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
    let client = ClientEndpoint::new_pinned(id).unwrap();
    let u = url(server.local_addr(), "https");
    let (holder, held) = tokio::join!(client.connect(&u), server.accept());
    let (_holder, _held) = (holder.unwrap(), held.unwrap());
    let res =
        establish_moq_client(&client, &u, Duration::from_secs(2), std::future::pending()).await;
    assert_eq!(res.err(), Some(SetupError::TransportUnavailable));
}

#[tokio::test]
async fn publisher_accept_is_bounded_and_the_node_stays_usable() {
    let (c, k, id) = certs_for("pub");
    let mut node = MoqPublishNode::bind(loopback(), &c, &k, "ns")
        .unwrap()
        .with_setup_timeout(Duration::from_millis(300))
        .with_accept_wait(Duration::from_millis(250));
    let addr = node.local_addr();

    // 1. Nobody arrives: bounded wait.
    let err = node.connect().await.unwrap_err();
    assert_eq!(
        err.downcast_ref::<SetupError>(),
        Some(&SetupError::AdmissionTimeout),
        "{err:#}"
    );

    // 2. A peer connects at the transport layer but never sends SETUP: bounded, then released.
    let client = ClientEndpoint::new_pinned(id).unwrap();
    let u = url(addr, "moqt");
    let t0 = Instant::now();
    let (pc, res) = tokio::join!(
        async {
            let pc = client.connect(&u).await.unwrap();
            // Hold the connection open; the server must be the one to give up.
            let closed = tokio::time::timeout(Duration::from_secs(3), pc.session().closed()).await;
            (pc, closed.is_ok())
        },
        node.connect()
    );
    let err = res.unwrap_err();
    assert_eq!(
        err.downcast_ref::<SetupError>(),
        Some(&SetupError::AdmissionTimeout),
        "{err:#}"
    );
    assert!(t0.elapsed() < Duration::from_secs(3));
    assert!(pc.1, "the server must close the connection it gave up on");
}
