//! What one viewer can make the publisher keep, over real QUIC. Live media objects are counted
//! exactly (process memory hides them behind the allocator). Each case has its own counter, so
//! the cases can run in parallel.

use bytes::Bytes;
use holochain_moq_protocol::TransportIdentity;
use holochain_moq_realtime::{
    certs,
    quic_transport::ClientEndpoint,
    transport::{Publication, SubscribeTransport, Subscription},
    LiveStats, MoqLivePublication, MoqSubscribeNode,
};
use moq_transport::{coding::TrackNamespace, serve, session::Session};
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

/// Small groups use up the streams a viewer allows, large ones the send window.
struct Shape {
    object: usize,
    pace: Duration,
}
/// At most 2 MB/s.
const SMALL: Shape = Shape {
    object: 4_000,
    pace: Duration::from_millis(2),
};
/// At most 2 MB/s.
const LARGE: Shape = Shape {
    object: 100_000,
    pace: Duration::from_millis(50),
};

struct Counted(Vec<u8>, Arc<AtomicUsize>);
impl AsRef<[u8]> for Counted {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        self.1.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Source {
    shape: Shape,
    publication: Option<MoqLivePublication>,
    identity: TransportIdentity,
    live: Arc<AtomicUsize>,
    sent: u32,
    dir: std::path::PathBuf,
}

impl Source {
    fn new(name: &str, shape: Shape) -> Self {
        let dir = std::env::temp_dir().join(format!("moq-backlog-{name}-{}", std::process::id()));
        let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
        let publication = MoqLivePublication::bind(
            "127.0.0.1:0".parse().unwrap(),
            &cert,
            &key,
            "alice",
            "generated",
        )
        .unwrap();
        Self {
            shape,
            publication: Some(publication),
            identity,
            live: Arc::default(),
            sent: 0,
            dir,
        }
    }

    fn url(&self) -> url::Url {
        url_of(self.publication.as_ref().unwrap().local_addr())
    }

    fn stats(&self) -> LiveStats {
        self.publication.as_ref().unwrap().stats()
    }

    async fn finish(mut self) {
        let publication = self.publication.take().unwrap();
        publication.finish(Duration::from_millis(300)).await;
        assert_eq!(self.live(), 0, "nothing outlives the publication");
    }

    fn live(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }

    /// Send for `time`, evenly paced, one object per group. Returns the most objects that were
    /// alive at once.
    async fn send_for(&mut self, time: Duration) -> usize {
        let start = Instant::now();
        let mut most = 0;
        while start.elapsed() < time {
            let mut payload = vec![0u8; self.shape.object];
            payload[..4].copy_from_slice(&self.sent.to_be_bytes());
            self.live.fetch_add(1, Ordering::SeqCst);
            let counted = Counted(payload, self.live.clone());
            self.publication
                .as_mut()
                .unwrap()
                .send(Bytes::from_owner(counted))
                .await
                .unwrap();
            self.sent += 1;
            most = most.max(self.live());
            tokio::time::sleep(self.shape.pace).await;
        }
        most
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn url_of(addr: SocketAddr) -> url::Url {
    format!("https://{addr}").parse().unwrap()
}

/// A normal viewer. Returns the sequence numbers it received once the stream ended.
async fn reader(url: url::Url, id: TransportIdentity) -> tokio::task::JoinHandle<Vec<u32>> {
    let mut node = MoqSubscribeNode::new_with_pinned_identity(url, "alice", id).unwrap();
    node.connect().await.unwrap();
    let mut sub = node.subscribe("generated").await.unwrap();
    tokio::spawn(async move {
        let _node = node;
        let mut got = Vec::new();
        while let Ok(Some(b)) = sub.recv().await {
            got.push(u32::from_be_bytes(b[..4].try_into().unwrap()));
        }
        got
    })
}

/// A viewer that subscribes, then stays connected (QUIC acknowledges and keeps alive) but takes no
/// more streams. The publisher must bound what it keeps, close that connection and release
/// everything, and a normal viewer beside it must not notice.
#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_that_takes_no_streams_is_bounded_and_then_closed() {
    let mut source = Source::new("hostile", SMALL);
    let healthy = reader(source.url(), source.identity).await;

    let client = ClientEndpoint::new_pinned(source.identity).unwrap();
    let pinned = client.connect(&source.url()).await.unwrap();
    let (session, _publisher, mut subscriber) =
        Session::connect(pinned.session().clone(), None, pinned.transport().moq())
            .await
            .unwrap();
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopped = stop.clone();
    let run = tokio::spawn(async move {
        let session = session.run();
        tokio::pin!(session);
        tokio::select! {
            _ = &mut session => {}
            _ = stopped.notified() => {}
        }
        std::future::pending::<()>().await; // keeps the session, reads nothing
    });
    let mut announced = subscriber.published_namespace().await.unwrap();
    announced.ok().unwrap();
    let (writer, track) =
        serve::Track::new(TrackNamespace::from_utf8_path("alice"), "generated").produce();
    let mut s = subscriber.clone();
    let subscription = tokio::spawn(async move {
        let _ = s.subscribe(writer).await;
    });
    source.send_for(Duration::from_millis(300)).await;
    tokio::time::timeout(Duration::from_secs(5), track.mode())
        .await
        .expect("the hostile viewer is subscribed")
        .unwrap();
    assert_eq!(source.stats().session_count(), 2);
    stop.notify_one();

    let from = source.sent;
    let most = source.send_for(Duration::from_secs(8)).await;
    let sent = (source.sent - from) as usize;
    println!("sent {sent} groups, at most {most} alive");
    // At most 2 s of groups wait. 8 s were sent, so without a limit nearly all of them would be
    // alive. Half leaves room for uneven scheduling.
    assert!(sent > 500 && most < sent / 2, "{most} of {sent} alive");
    assert_eq!(source.stats().session_count(), 2, "not closed yet");

    // The oldest group has waited 30 s soon after this.
    source.send_for(Duration::from_secs(26)).await;
    let stats = source.stats();
    assert_eq!((stats.session_count(), stats.stalled_viewers()), (1, 1));
    assert!(stats.groups_skipped() > 0);
    assert!(source.live() <= 100, "{} still alive", source.live());
    // The close is the existing retryable overload code, never an admission refusal.
    let closed = tokio::time::timeout(Duration::from_secs(1), pinned.session().closed())
        .await
        .expect("closed by the publisher");
    let text = format!("{closed:?}");
    assert!(text.contains("hm-admission/overload"), "{text}");

    let sent = source.sent;
    source.finish().await;
    let got = healthy.await.unwrap();
    assert!(got.windows(2).all(|w| w[0] < w[1]), "in order");
    assert!(
        got.len() as u32 > sent * 9 / 10,
        "the normal viewer got {} of {sent}",
        got.len()
    );
    run.abort();
    subscription.abort();
}

/// Forward UDP between one client and `to`, at most `rate` bytes a second towards the client: a link
/// slower than the stream. It delays and does not drop: when loss lets a group arrive after a newer
/// one, `moq-transport` 0.16.2 ends the viewer's subscription, which is a different matter.
async fn slow_link(to: SocketAddr, rate: usize) -> SocketAddr {
    const QUEUE: usize = 65536;
    let front = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let back = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
    back.connect(to).await.unwrap();
    let addr = front.local_addr().unwrap();
    let client = Arc::new(tokio::sync::OnceCell::<SocketAddr>::new());
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(QUEUE);
    let (f, b, c) = (front.clone(), back.clone(), client.clone());
    tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        while let Ok((n, from)) = f.recv_from(&mut buf).await {
            let _ = c.set(from);
            let _ = b.send(&buf[..n]).await;
        }
    });
    tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        while let Ok(n) = back.recv(&mut buf).await {
            assert!(
                tx.try_send(buf[..n].to_vec()).is_ok(),
                "the slow link dropped a packet"
            );
        }
    });
    tokio::spawn(async move {
        let mut next = tokio::time::Instant::now();
        while let Some(packet) = rx.recv().await {
            // Make up for late timers, by at most 50 ms.
            next = next.max(tokio::time::Instant::now() - Duration::from_millis(50))
                + Duration::from_secs_f64(packet.len() as f64 / rate as f64);
            let _ = front.send_to(&packet, client.get().unwrap()).await;
            tokio::time::sleep_until(next).await;
        }
    });
    addr
}

/// An honest viewer whose link carries much less than the stream. It must stay connected and keep
/// receiving, in order and with gaps, while the publisher keeps a bounded backlog for it.
async fn slow_viewer(name: &str, shape: Shape) {
    let mut source = Source::new(name, shape);
    let addr = source.publication.as_ref().unwrap().local_addr();
    let link = slow_link(addr, 400_000).await;
    let slow = reader(url_of(link), source.identity).await;
    source.send_for(Duration::from_secs(1)).await;

    let first = source.send_for(Duration::from_secs(7)).await;
    let second = source.send_for(Duration::from_secs(7)).await;
    let stats = source.stats();
    println!(
        "{name}: sent {}, at most {first} then {second} alive, skipped {}, sessions {}",
        source.sent,
        stats.groups_skipped(),
        stats.session_count()
    );
    assert_eq!((stats.session_count(), stats.stalled_viewers()), (1, 0));
    assert!(
        stats.groups_skipped() > 0,
        "the link was not the bottleneck"
    );
    // Without a limit the backlog would double from the first half to the second.
    assert!(
        second < first * 3 / 2,
        "still growing: {first} then {second}"
    );

    let sent = source.sent;
    source.finish().await;
    let got = slow.await.unwrap();
    let last = *got.last().unwrap();
    println!("{name}: got {} of {sent}, up to {last}", got.len());
    assert!(got.windows(2).all(|w| w[0] < w[1]), "in order");
    // It skipped ahead: without gaps the link would carry about a fifth of the large groups.
    assert!(got.len() >= 20 && last > sent / 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_link_with_small_groups_gets_gaps_and_stays_connected() {
    slow_viewer("small", SMALL).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_link_with_large_groups_gets_gaps_and_stays_connected() {
    slow_viewer("large", LARGE).await;
}
