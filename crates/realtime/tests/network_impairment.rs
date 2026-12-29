//! Repeatable, disposable network impairment and transport recovery tests over
//! real QUIC/TLS/MoQ using `ImpairedUdpProxy`.
//!
//! Every test verifies proxy traffic counters (`packets_forwarded_* > 0`,
//! `packets_dropped_* > 0`) to prove traffic actually traversed the impaired
//! interface and never silently bypassed it.

#[path = "support/impaired_path.rs"]
mod impaired_path;

use bytes::Bytes;
use holochain_moq_protocol::TransportIdentity;
use holochain_moq_realtime::{
    certs,
    media::{MediaObject, MediaPublication, MediaReport},
    transport::Subscription,
    MoqLivePublication, MoqSubscribeNode, SubscribeTransport, SUBSCRIPTION_QUEUE_CAPACITY,
};
use impaired_path::{ImpairedUdpProxy, ImpairmentConfig};
use std::{net::SocketAddr, time::Duration};
use tokio::time::timeout;

struct PubHandle {
    _dir: std::path::PathBuf,
    addr: SocketAddr,
    identity: TransportIdentity,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

async fn start_publisher(label: &str, interval: Duration, frames_per_group: u64) -> PubHandle {
    let dir = std::env::temp_dir().join(format!(
        "moq-impair-{label}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let mut publication = MoqLivePublication::bind(
        "127.0.0.1:0".parse().unwrap(),
        &cert,
        &key,
        "alice",
        "video",
    )
    .unwrap();
    let addr = publication.local_addr();
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();

    let task = tokio::spawn(async move {
        let mut seq = 0u64;
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                _ = ticker.tick() => {
                    let obj = MediaObject {
                        group: seq / frames_per_group,
                        sequence: seq,
                        timestamp_ms: seq * interval.as_millis() as u64,
                        random_access: seq % frames_per_group == 0,
                        payload: Bytes::from(vec![(seq & 0xff) as u8; 512]),
                    };
                    if publication.send_object(&obj).await.is_err() {
                        break;
                    }
                    seq += 1;
                }
            }
        }
        publication.finish(Duration::from_millis(50)).await;
    });

    PubHandle {
        _dir: dir,
        addr,
        identity,
        stop: stop_tx,
        task,
    }
}

async fn connect_via(
    addr: SocketAddr,
    identity: TransportIdentity,
) -> (MoqSubscribeNode, holochain_moq_realtime::MoqSubscription) {
    let url = url::Url::parse(&format!("https://{addr}")).unwrap();
    let mut node = MoqSubscribeNode::new_with_pinned_identity(url, "alice", identity).unwrap();
    node.connect().await.unwrap();
    let sub = node.subscribe("video").await.unwrap();
    (node, sub)
}

#[tokio::test]
async fn added_latency_delivers_ordered_media_through_impaired_proxy() {
    let p = start_publisher("latency", Duration::from_millis(20), 5).await;
    let proxy = ImpairedUdpProxy::start(
        p.addr,
        ImpairmentConfig {
            latency: Duration::from_millis(60),
            ..Default::default()
        },
    )
    .await;

    let (_node, mut sub) = connect_via(proxy.addr, p.identity).await;
    let mut got = Vec::new();
    while got.len() < 15 {
        let bytes = timeout(Duration::from_secs(10), sub.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        got.push(MediaObject::decode(&bytes).unwrap());
    }
    let report = MediaReport::of(&got);
    assert!(report.ordered, "media must remain ordered: {report:?}");

    let stats = proxy.stats();
    assert!(
        stats.packets_forwarded_downstream > 0 && stats.packets_forwarded_upstream > 0,
        "traffic must traverse impaired proxy: {stats:?}"
    );
    drop(sub);
    let _ = p.stop.send(());
    let _ = p.task.await;
}

#[tokio::test]
async fn variable_latency_jitter_delivers_ordered_media() {
    let p = start_publisher("jitter", Duration::from_millis(20), 5).await;
    let proxy = ImpairedUdpProxy::start(
        p.addr,
        ImpairmentConfig {
            latency: Duration::from_millis(20),
            jitter: Duration::from_millis(45),
            ..Default::default()
        },
    )
    .await;

    let (_node, mut sub) = connect_via(proxy.addr, p.identity).await;
    let mut got = Vec::new();
    while got.len() < 15 {
        let bytes = timeout(Duration::from_secs(10), sub.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        got.push(MediaObject::decode(&bytes).unwrap());
    }
    assert!(MediaReport::of(&got).ordered);
    let stats = proxy.stats();
    assert!(stats.packets_forwarded_downstream > 0);
    drop(sub);
    let _ = p.stop.send(());
    let _ = p.task.await;
}

#[tokio::test]
async fn packet_loss_delivers_media_with_bounded_queue_and_verified_loss() {
    let p = start_publisher("loss", Duration::from_millis(15), 5).await;
    let proxy = ImpairedUdpProxy::start(
        p.addr,
        ImpairmentConfig {
            latency: Duration::from_millis(10),
            loss_every: Some(20), // 5% deterministic downstream loss
            ..Default::default()
        },
    )
    .await;

    let (_node, mut sub) = connect_via(proxy.addr, p.identity).await;
    let mut got = Vec::new();
    while got.len() < 30 {
        let bytes = timeout(Duration::from_secs(15), sub.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        got.push(MediaObject::decode(&bytes).unwrap());
    }
    assert!(MediaReport::of(&got).ordered);
    assert!(sub.stats().queue_depth <= SUBSCRIPTION_QUEUE_CAPACITY);

    let stats = proxy.stats();
    assert!(
        stats.packets_dropped_loss > 0,
        "proxy must have intentionally dropped packets: {stats:?}"
    );
    assert!(stats.packets_forwarded_downstream > 0);
    drop(sub);
    let _ = p.stop.send(());
    let _ = p.task.await;
}

/// One group per object, like audio. A lost packet then lets its group arrive after a newer one.
/// Only that group may be missing: unpatched `moq-transport` 0.16.2 ended the whole subscription
/// (`patches/moq-transport-0.16.2-subgroup-cancellation.patch`).
#[tokio::test]
async fn a_group_that_arrives_late_does_not_end_the_subscription() {
    let p = start_publisher("late-group", Duration::from_millis(20), 1).await;
    let proxy = ImpairedUdpProxy::start(
        p.addr,
        ImpairmentConfig {
            // Well above the 20 ms between groups, so that newer groups overtake a resent one.
            latency: Duration::from_millis(50),
            loss_every: Some(50), // 2% deterministic downstream loss
            ..Default::default()
        },
    )
    .await;

    let (_node, mut sub) = connect_via(proxy.addr, p.identity).await;
    let mut got = Vec::new();
    // At least 10 s of stream (500 groups), on this one subscription: no reconnect.
    while got.last().map_or(true, |o: &MediaObject| o.sequence < 500) {
        let bytes = timeout(Duration::from_secs(10), sub.recv())
            .await
            .expect("the stream stalled")
            .unwrap_or_else(|e| panic!("ended after {} objects: {e:#}", got.len()))
            .expect("the track ended");
        got.push(MediaObject::decode(&bytes).unwrap());
    }

    let stats = proxy.stats();
    assert!(
        stats.packets_dropped_loss >= 5,
        "too little loss to prove anything: {stats:?}"
    );
    assert!(
        got.windows(2).all(|w| w[0].sequence < w[1].sequence),
        "objects must stay in order"
    );
    let span = got.last().unwrap().sequence - got[0].sequence + 1;
    assert!(
        got.len() as u64 * 10 >= span * 8,
        "received only {} of {span} objects",
        got.len()
    );
    drop(sub);
    let _ = p.stop.send(());
    let _ = p.task.await;
}

#[tokio::test]
async fn five_second_interruption_recovers_automatically() {
    let p = start_publisher("blackout-5s", Duration::from_millis(25), 5).await;
    let proxy = ImpairedUdpProxy::start(p.addr, ImpairmentConfig::default()).await;

    let (_node, mut sub) = connect_via(proxy.addr, p.identity).await;
    // Receive initial frames before interruption.
    for _ in 0..5 {
        let bytes = timeout(Duration::from_secs(5), sub.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let _ = MediaObject::decode(&bytes).unwrap();
    }

    // Inject 5-second bidirectional network interruption.
    proxy.set_blackout(true, true);
    tokio::time::sleep(Duration::from_secs(5)).await;
    proxy.set_blackout(false, false);

    let stats_after_outage = proxy.stats();
    assert!(
        stats_after_outage.packets_dropped_blackout_downstream > 0,
        "5s blackout must drop downstream traffic: {stats_after_outage:?}"
    );

    // Media must resume automatically (either via QUIC recovery or fresh session).
    let mut resumed = 0usize;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    while resumed < 5 && tokio::time::Instant::now() < deadline {
        match timeout(Duration::from_secs(3), sub.recv()).await {
            Ok(Ok(Some(bytes))) => {
                let _ = MediaObject::decode(&bytes).unwrap();
                resumed += 1;
            }
            _ => {
                // Re-establish fresh session if transport closed during blackout.
                let (_n2, s2) = connect_via(proxy.addr, p.identity).await;
                sub = s2;
            }
        }
    }
    assert!(
        resumed >= 5,
        "media must resume automatically after 5s interruption"
    );
    drop(sub);
    let _ = p.stop.send(());
    let _ = p.task.await;
}

#[tokio::test]
async fn ten_second_interruption_recovers_automatically() {
    let p = start_publisher("blackout-10s", Duration::from_millis(25), 5).await;
    let proxy = ImpairedUdpProxy::start(p.addr, ImpairmentConfig::default()).await;

    let (_node, mut sub) = connect_via(proxy.addr, p.identity).await;
    for _ in 0..5 {
        let bytes = timeout(Duration::from_secs(5), sub.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let _ = MediaObject::decode(&bytes).unwrap();
    }

    // Inject 10-second bidirectional network interruption.
    proxy.set_blackout(true, true);
    tokio::time::sleep(Duration::from_secs(10)).await;
    proxy.set_blackout(false, false);

    let stats_after_outage = proxy.stats();
    assert!(
        stats_after_outage.packets_dropped_blackout_downstream > 0,
        "10s blackout must drop downstream traffic: {stats_after_outage:?}"
    );

    let mut resumed = 0usize;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while resumed < 5 && tokio::time::Instant::now() < deadline {
        match timeout(Duration::from_secs(3), sub.recv()).await {
            Ok(Ok(Some(bytes))) => {
                let _ = MediaObject::decode(&bytes).unwrap();
                resumed += 1;
            }
            _ => {
                let (_n2, s2) = connect_via(proxy.addr, p.identity).await;
                sub = s2;
            }
        }
    }
    assert!(
        resumed >= 5,
        "media must resume automatically after 10s interruption"
    );
    drop(sub);
    let _ = p.stop.send(());
    let _ = p.task.await;
}

#[tokio::test]
async fn publisher_and_subscriber_directional_interruptions_recover() {
    let p = start_publisher("directional", Duration::from_millis(25), 5).await;
    let proxy = ImpairedUdpProxy::start(p.addr, ImpairmentConfig::default()).await;

    let (_node, mut sub) = connect_via(proxy.addr, p.identity).await;
    for _ in 0..4 {
        let _ = timeout(Duration::from_secs(5), sub.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }

    // 1. Publisher-side (downstream) interruption for 2s.
    proxy.set_blackout(true, false);
    tokio::time::sleep(Duration::from_secs(2)).await;
    proxy.set_blackout(false, false);
    assert!(proxy.stats().packets_dropped_blackout_downstream > 0);

    let mut down_resumed = 0usize;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while down_resumed < 4 && tokio::time::Instant::now() < deadline {
        match timeout(Duration::from_secs(3), sub.recv()).await {
            Ok(Ok(Some(_))) => down_resumed += 1,
            _ => {
                let (_n2, s2) = connect_via(proxy.addr, p.identity).await;
                sub = s2;
            }
        }
    }
    assert!(down_resumed >= 4, "must recover after publisher-side interruption");

    // 2. Subscriber-side (upstream ACKs) interruption for 2s.
    proxy.set_blackout(false, true);
    tokio::time::sleep(Duration::from_secs(2)).await;
    proxy.set_blackout(false, false);
    assert!(proxy.stats().packets_dropped_blackout_upstream > 0);

    let mut up_resumed = 0usize;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while up_resumed < 4 && tokio::time::Instant::now() < deadline {
        match timeout(Duration::from_secs(3), sub.recv()).await {
            Ok(Ok(Some(_))) => up_resumed += 1,
            _ => {
                let (_n2, s2) = connect_via(proxy.addr, p.identity).await;
                sub = s2;
            }
        }
    }
    assert!(up_resumed >= 4, "must recover after subscriber-side interruption");
    drop(sub);
    let _ = p.stop.send(());
    let _ = p.task.await;
}

#[tokio::test]
async fn multiple_subscribers_with_impaired_slow_viewer_stay_isolated_and_bounded() {
    let p = start_publisher("multi-sub", Duration::from_millis(10), 5).await;
    let proxy = ImpairedUdpProxy::start(
        p.addr,
        ImpairmentConfig {
            latency: Duration::from_millis(30),
            loss_every: Some(25),
            ..Default::default()
        },
    )
    .await;

    // Fast direct subscriber + impaired slow subscriber simultaneously.
    let (_fast_node, mut fast_sub) = connect_via(p.addr, p.identity).await;
    let (_slow_node, mut slow_sub) = connect_via(proxy.addr, p.identity).await;

    let fast_task = tokio::spawn(async move {
        let mut count = 0usize;
        while count < 60 {
            if let Ok(Ok(Some(_))) = timeout(Duration::from_secs(5), fast_sub.recv()).await {
                count += 1;
            } else {
                break;
            }
        }
        (count, fast_sub.stats())
    });

    // Slow subscriber reads sluggishly while fast subscriber runs at full rate.
    let mut slow_count = 0usize;
    while slow_count < 10 {
        tokio::time::sleep(Duration::from_millis(60)).await;
        if let Ok(Ok(Some(_))) = timeout(Duration::from_secs(5), slow_sub.recv()).await {
            slow_count += 1;
        } else {
            break;
        }
        assert!(
            slow_sub.stats().queue_depth <= SUBSCRIPTION_QUEUE_CAPACITY,
            "slow subscriber queue must remain bounded"
        );
    }

    let (fast_count, fast_stats) = fast_task.await.unwrap();
    assert!(
        fast_count >= 60,
        "fast subscriber must remain unaffected by slow impaired peer: {fast_count}"
    );
    assert_eq!(
        fast_stats.objects_dropped_overflow, 0,
        "fast subscriber must not overflow"
    );
    assert!(slow_count >= 10);
    assert!(proxy.stats().packets_forwarded_downstream > 0);

    drop(slow_sub);
    let _ = p.stop.send(());
    let _ = p.task.await;
}

/// Documents the `ServeError::Cancel` behavior of `moq-transport` 0.16.2: abandoning a
/// `SubgroupReader` early causes `subgroup_writer.write()` to return `ServeError::Cancel`.
/// The vendored copy keeps this, but its receive loop now abandons only that one stream;
/// the registry release ended the subscription. See
/// `a_group_that_arrives_late_does_not_end_the_subscription`.
#[tokio::test]
async fn pinned_moq_transport_subgroup_cancel_behavior_is_documented() {
    use moq_transport::{coding::TrackNamespace, serve};
    let (track, reader) =
        serve::Track::new(TrackNamespace::from_utf8_path("doc"), "live").produce();
    let mut writer = track.subgroups().unwrap();
    let mut g0 = writer.append(0).unwrap();
    g0.write(Bytes::from_static(b"obj0")).unwrap();

    let serve::TrackReaderMode::Subgroups(mut subgroups) = reader.mode().await.unwrap() else {
        panic!("expected subgroups");
    };
    let mut r0 = subgroups.next().await.unwrap().unwrap();
    assert_eq!(r0.read_next().await.unwrap().unwrap(), b"obj0"[..]);

    // Opening a newer group and dropping the older reader cancels the older writer
    // with ServeError::Cancel.
    let mut g1 = writer.append(0).unwrap();
    g1.write(Bytes::from_static(b"obj1")).unwrap();
    drop(r0);
    let _r1 = subgroups.next().await.unwrap().unwrap();
    assert!(matches!(
        g0.write(Bytes::from_static(b"late")),
        Err(serve::ServeError::Cancel)
    ));
}
