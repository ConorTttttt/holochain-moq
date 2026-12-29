//! One viewer's own view of the live track, with a limit on the media it can make the publisher keep.
//!
//! `moq-transport` starts a task for every group a session sees and never limits them. A task that
//! cannot open a stream, because the viewer takes no more or its link is too slow, keeps its group.
//! Reading the shared track directly, one such viewer therefore makes the publisher hold the whole
//! stream from then on. Waiting tasks can also send their groups out of order, and the receiving
//! `moq-transport` ends the subscription when an older group follows a newer one.
//!
//! So each session reads a track of its own, and [`run`] copies the shared one into it (payloads are
//! shared, not copied):
//!
//! * a group is handed over only when `moq-transport` has written the one before it completely. Every
//!   payload carries a [`Lease`], which shows when that is. This keeps the order;
//! * the groups after it wait here. With more than [`ViewerLimits::max_bytes`], or one that has
//!   waited for [`ViewerLimits::skip_after`], all but the newest are dropped: the documented
//!   behaviour for a viewer that cannot keep up;
//! * a finished group that is still not written after [`ViewerLimits::close_after`] means that the
//!   viewer takes nothing, or far too little. Only ending the connection releases it, so [`run`]
//!   reports [`Ended::Stalled`].
//!
//! The newest group does not count: the publication holds that one anyway. Neither does data already
//! copied into the QUIC send buffer, which [`crate::quic_transport::SERVER_SEND_WINDOW`] limits for
//! each connection.

use anyhow::{Context, Result};
use bytes::Bytes;
use moq_transport::serve::{
    ServeError, Subgroup, SubgroupObjectReader, SubgroupReader, SubgroupWriter, SubgroupsReader,
    SubgroupsWriter,
};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Weak,
    },
    time::Duration,
};
use tokio::{sync::Notify, time::Instant};

/// How much a single viewer may make the publisher keep.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ViewerLimits {
    /// Bytes of waiting groups above which only the newest is kept.
    pub max_bytes: usize,
    /// Age of the oldest queued group from which only the newest is kept.
    pub skip_after: Duration,
    /// How long one finished group may take to be written before the connection is given up.
    pub close_after: Duration,
}

impl Default for ViewerLimits {
    fn default() -> Self {
        Self {
            max_bytes: MAX_VIEWER_BACKLOG_BYTES,
            skip_after: VIEWER_SKIP_AFTER,
            close_after: VIEWER_CLOSE_AFTER,
        }
    }
}

/// See [`ViewerLimits::max_bytes`]. About 25 s of a 5 Mbit/s stream, so normally the age decides.
pub const MAX_VIEWER_BACKLOG_BYTES: usize = 16 * 1024 * 1024;
/// See [`ViewerLimits::skip_after`].
pub const VIEWER_SKIP_AFTER: Duration = Duration::from_secs(2);
/// See [`ViewerLimits::close_after`]. Groups may last 10 s (the longest keyframe interval), and a
/// slow link needs longer than that for one, hence not shorter. On a private stream each reconnect
/// costs a signature.
pub const VIEWER_CLOSE_AFTER: Duration = Duration::from_secs(30);

/// What the limits did, over the life of a publication.
#[derive(Debug, Default)]
pub(crate) struct ViewerCounters {
    /// A lower bound: a group that the source replaced before it was seen here is not counted.
    pub groups_skipped: AtomicU64,
    pub stalled: AtomicU64,
}

/// Why [`run`] returned.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The source finished; the viewer's track has ended too.
    Source,
    /// A group was not written within [`ViewerLimits::close_after`]. The connection must be closed.
    Stalled,
}

/// Held by every payload of the group handed over last. Dropped when `moq-transport` is done with it.
struct Lease(Arc<Notify>);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

struct Leased {
    payload: Bytes,
    _lease: Arc<Lease>,
}

impl AsRef<[u8]> for Leased {
    fn as_ref(&self) -> &[u8] {
        &self.payload
    }
}

/// The group being copied; the source may still add to it.
struct Current {
    from: SubgroupReader,
    to: SubgroupWriter,
    lease: Arc<Lease>,
}

impl Current {
    async fn copy(&mut self, mut object: SubgroupObjectReader) -> Result<(), ServeError> {
        let mut to = self
            .to
            .create(object.size, Some(object.extension_headers.clone()))?;
        while let Some(payload) = object.read().await? {
            to.write(Bytes::from_owner(Leased {
                payload,
                _lease: self.lease.clone(),
            }))?;
        }
        Ok(())
    }

    /// Copy what the group already contains (the source finishes a group before it opens the next).
    async fn finish(mut self) -> Result<(), ServeError> {
        while self.from.pos() < self.from.len() {
            let Some(object) = self.from.next().await? else {
                break;
            };
            self.copy(object).await?;
        }
        Ok(())
    }
}

/// The group handed over last.
struct Sent {
    group_id: u64,
    subgroup_id: u64,
    bytes: usize,
    lease: Weak<Lease>,
    /// Since when it is finished and waits only for the viewer.
    waits_since: Option<Instant>,
}

/// A group not handed over yet.
struct Queued {
    group: SubgroupReader,
    /// Size and time when the source moved on; `None` for the newest.
    finished: Option<(usize, Instant)>,
}

/// Bytes in a finished group that were not read yet.
async fn size(group: &SubgroupReader) -> Result<usize, ServeError> {
    let mut group = group.clone();
    let mut bytes = 0;
    while group.pos() < group.len() {
        match group.next().await? {
            Some(object) => bytes += object.size,
            None => break,
        }
    }
    Ok(bytes)
}

/// Copy `source` into `viewer` until the source ends or the viewer has stalled. Never waits for the
/// viewer in a way the source could notice.
pub(crate) async fn run(
    mut source: SubgroupsReader,
    mut viewer: SubgroupsWriter,
    limits: ViewerLimits,
    counters: &ViewerCounters,
) -> Result<Ended> {
    let written = Arc::new(Notify::new());
    let mut current: Option<Current> = None;
    let mut sent: Option<Sent> = None;
    let mut queue: VecDeque<Queued> = VecDeque::new();
    let mut source_ended = false;

    loop {
        // Hand over the next group once the one before it is written.
        while !queue.is_empty() && sent.as_ref().is_none_or(|s| s.lease.strong_count() == 0) {
            skip(&mut queue, &sent, &limits, counters);
            let Queued { group, finished } = queue.pop_front().expect("checked");
            let to = viewer
                .create(Subgroup {
                    group_id: group.group_id,
                    subgroup_id: group.subgroup_id,
                    priority: group.priority,
                })
                .context("opening a group for a viewer")?;
            let lease = Arc::new(Lease(written.clone()));
            let mut handed = Sent {
                group_id: group.group_id,
                subgroup_id: group.subgroup_id,
                bytes: 0,
                lease: Arc::downgrade(&lease),
                waits_since: None,
            };
            let copy = Current {
                from: group,
                to,
                lease,
            };
            if let Some((bytes, _)) = finished {
                handed.bytes = bytes;
                handed.waits_since = Some(Instant::now());
                copy.finish().await.context("copying a group")?;
            } else {
                current = Some(copy);
            }
            sent = Some(handed);
            // This runs in the session's own task: let it pick the group up before the next one.
            tokio::task::yield_now().await;
            if !queue.is_empty() {
                let_go(&mut viewer, &mut sent)?;
            }
        }
        if source_ended && queue.is_empty() {
            return Ok(Ended::Source);
        }
        let close_at = sent
            .as_ref()
            .filter(|s| s.lease.strong_count() > 0)
            .and_then(|s| s.waits_since)
            .map(|t| t + limits.close_after);

        tokio::select! {
            biased;
            _ = async { tokio::time::sleep_until(close_at.expect("checked")).await }, if close_at.is_some() => {
                // It may have been written since the timer was set.
                if sent.as_ref().is_some_and(|s| s.lease.strong_count() > 0) {
                    counters.stalled.fetch_add(1, Ordering::Relaxed);
                    return Ok(Ended::Stalled);
                }
            }
            object = async { current.as_mut().expect("checked").from.next().await }, if current.is_some() => {
                match object.context("reading the live track")? {
                    Some(object) => {
                        if let Some(s) = &mut sent {
                            s.bytes += object.size;
                        }
                        let current = current.as_mut().expect("still open");
                        current.copy(object).await.context("copying an object")?;
                    }
                    // The source finished this group; dropping the writer finishes it here too.
                    None => current = None,
                }
            }
            group = source.next(), if !source_ended => {
                if let Some(done) = current.take() {
                    if let Some(s) = &mut sent {
                        s.bytes += size(&done.from).await?;
                    }
                    done.finish().await.context("finishing a group")?;
                }
                let group = group.context("reading the live track")?;
                // Whatever came before is finished now.
                if let Some(last) = queue.back_mut() {
                    last.finished = Some((size(&last.group).await?, Instant::now()));
                } else if let Some(s) = sent.as_mut().filter(|s| s.waits_since.is_none()) {
                    s.waits_since = Some(Instant::now());
                }
                let Some(group) = group else {
                    source_ended = true;
                    continue;
                };
                queue.push_back(Queued { group, finished: None });
                let_go(&mut viewer, &mut sent)?;
                skip(&mut queue, &sent, &limits, counters);
            }
            _ = written.notified(), if !queue.is_empty() => {}
        }
    }
}

/// The viewer's track itself refers to the group handed over last. Replace that with an empty group,
/// which is never sent, so that only a group still being written holds a lease.
fn let_go(viewer: &mut SubgroupsWriter, sent: &mut Option<Sent>) -> Result<()> {
    if let Some(s) = sent.as_mut().filter(|s| s.lease.strong_count() > 0) {
        s.subgroup_id += 1;
        viewer
            .create(Subgroup {
                group_id: s.group_id,
                subgroup_id: s.subgroup_id,
                priority: 0,
            })
            .context("letting go of a group")?;
    }
    Ok(())
}

/// Keep only the newest group if too much waits, or for too long.
fn skip(
    queue: &mut VecDeque<Queued>,
    sent: &Option<Sent>,
    limits: &ViewerLimits,
    counters: &ViewerCounters,
) {
    let writing = sent
        .as_ref()
        .filter(|s| s.lease.strong_count() > 0)
        .map_or(0, |s| s.bytes);
    let finished = || queue.iter().filter_map(|q| q.finished);
    let bytes = writing + finished().map(|(bytes, _)| bytes).sum::<usize>();
    let oldest = finished().map(|(_, since)| since).next();
    if bytes > limits.max_bytes || oldest.is_some_and(|t| t.elapsed() >= limits.skip_after) {
        let old = queue.len() - 1;
        queue.drain(..old);
        counters
            .groups_skipped
            .fetch_add(old as u64, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moq_transport::{
        coding::TrackNamespace,
        serve::{Track, TrackReaderMode},
    };

    const LIMITS: ViewerLimits = ViewerLimits {
        max_bytes: 1000,
        skip_after: Duration::from_secs(2),
        close_after: Duration::from_secs(10),
    };

    async fn track() -> (SubgroupsWriter, SubgroupsReader) {
        let (w, r) = Track::new(TrackNamespace::from_utf8_path("a"), "t").produce();
        let w = w.subgroups().unwrap();
        let TrackReaderMode::Subgroups(r) = r.mode().await.unwrap() else {
            unreachable!()
        };
        (w, r)
    }

    struct Rig {
        source: SubgroupsWriter,
        viewer: SubgroupsReader,
        counters: Arc<ViewerCounters>,
        run: tokio::task::JoinHandle<Ended>,
    }

    async fn rig() -> Rig {
        let (source, from) = track().await;
        let (to, viewer) = track().await;
        let counters = Arc::new(ViewerCounters::default());
        let c = counters.clone();
        let run = tokio::spawn(async move { run(from, to, LIMITS, &c).await.unwrap() });
        Rig {
            source,
            viewer,
            counters,
            run,
        }
    }

    /// The next group with media: an empty one with a higher subgroup id only lets go of a group.
    async fn next_group(viewer: &mut SubgroupsReader) -> SubgroupReader {
        loop {
            let g = viewer.next().await.unwrap().unwrap();
            if g.subgroup_id == 0 {
                return g;
            }
        }
    }

    impl Rig {
        fn send(&mut self, payload: &'static [u8]) {
            let mut g = self.source.append(0).unwrap();
            g.write(Bytes::from_static(payload)).unwrap();
        }
        async fn settle(&self) {
            for _ in 0..50 {
                tokio::task::yield_now().await;
            }
        }
        fn skipped(&self) -> u64 {
            self.counters.groups_skipped.load(Ordering::Relaxed)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_reading_viewer_gets_every_group_and_the_end() {
        let mut r = rig().await;
        for i in 0..500u64 {
            r.send(b"0123456789012345678901234567890123456789");
            let mut g = next_group(&mut r.viewer).await;
            assert_eq!(g.group_id, i);
            assert_eq!(g.read_next().await.unwrap().unwrap().len(), 40);
            assert!(g.read_next().await.unwrap().is_none(), "the group ends");
        }
        assert_eq!(r.skipped(), 0);
        drop(r.source);
        assert!(r.viewer.next().await.unwrap().is_none());
        assert_eq!(r.run.await.unwrap(), Ended::Source);
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_viewer_gets_the_open_group_from_its_first_object_and_then_the_rest() {
        let (mut source, from) = track().await;
        let mut g = source.append(0).unwrap();
        g.write(Bytes::from_static(b"key")).unwrap();
        g.write(Bytes::from_static(b"d1")).unwrap();
        let (to, mut viewer) = track().await;
        tokio::spawn(async move { run(from, to, LIMITS, &ViewerCounters::default()).await });
        let mut got = viewer.next().await.unwrap().unwrap();
        assert_eq!(got.read_next().await.unwrap().unwrap(), "key");
        assert_eq!(got.read_next().await.unwrap().unwrap(), "d1");
        // The last object and the next group arrive together: nothing of the old group is lost.
        g.write(Bytes::from_static(b"d2")).unwrap();
        drop(g);
        source
            .append(0)
            .unwrap()
            .write(Bytes::from_static(b"key2"))
            .unwrap();
        assert_eq!(got.read_next().await.unwrap().unwrap(), "d2");
        assert!(got.read_next().await.unwrap().is_none());
        drop(got);
        let mut next = next_group(&mut viewer).await;
        assert_eq!(next.read_next().await.unwrap().unwrap(), "key2");
    }

    /// A group the viewer does not let go of stands for a `moq-transport` task that cannot send.
    async fn stuck(r: &mut Rig, payload: &'static [u8]) -> SubgroupReader {
        r.send(payload);
        next_group(&mut r.viewer).await
    }

    #[tokio::test(start_paused = true)]
    async fn a_short_hiccup_loses_nothing_and_keeps_the_order() {
        let mut r = rig().await;
        let first = stuck(&mut r, b"0").await;
        for _ in 0..3 {
            r.send(b"later");
            r.settle().await;
        }
        drop(first);
        for want in 1..=3 {
            let mut g = next_group(&mut r.viewer).await;
            assert_eq!(g.group_id, want);
            assert_eq!(g.read_next().await.unwrap().unwrap(), "later");
        }
        assert_eq!(r.skipped(), 0);
    }

    /// With long groups nothing new arrives for a while, so the age also counts at the hand-over.
    #[tokio::test(start_paused = true)]
    async fn a_group_that_got_too_old_in_the_queue_is_not_handed_over() {
        let mut r = rig().await;
        let first = stuck(&mut r, b"0").await;
        r.send(b"1");
        r.settle().await;
        r.send(b"2");
        r.settle().await;
        assert_eq!(r.skipped(), 0);
        tokio::time::sleep(Duration::from_secs(9)).await;
        drop(first);
        assert_eq!(next_group(&mut r.viewer).await.group_id, 2);
        assert_eq!(r.skipped(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn the_byte_limit_keeps_only_the_newest_group() {
        static PAYLOAD: [u8; 300] = [7; 300];
        let mut r = rig().await;
        let first = stuck(&mut r, &PAYLOAD).await;
        // 300 being written + 2 x 300 finished in the queue + the newest: within 1000.
        for _ in 0..3 {
            r.send(&PAYLOAD);
            r.settle().await;
        }
        assert_eq!(r.skipped(), 0);
        r.send(&PAYLOAD);
        r.settle().await;
        assert_eq!(r.skipped(), 3);
        // The end of the source does not lose the last group.
        drop(r.source);
        drop(first);
        let mut g = next_group(&mut r.viewer).await;
        assert_eq!(g.group_id, 4);
        assert_eq!(g.read_next().await.unwrap().unwrap().len(), 300);
        assert_eq!(r.run.await.unwrap(), Ended::Source);
    }

    #[tokio::test(start_paused = true)]
    async fn an_old_waiting_group_first_skips_and_then_ends_the_connection() {
        let mut r = rig().await;
        let _first = stuck(&mut r, b"x").await;
        let start = Instant::now();
        let mut first_skip = None;
        while !r.run.is_finished() {
            r.send(b"x");
            r.settle().await;
            if r.skipped() > 0 {
                first_skip.get_or_insert(start.elapsed().as_millis());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(start.elapsed() < Duration::from_secs(12), "never ended");
        }
        assert!(
            (2000..2500).contains(&first_skip.unwrap()),
            "{first_skip:?}"
        );
        assert!(start.elapsed() >= Duration::from_secs(10));
        assert_eq!(r.run.await.unwrap(), Ended::Stalled);
    }

    /// The newest group is not a backlog, however long the source pauses, and a group that was
    /// released must not end the connection later.
    #[tokio::test(start_paused = true)]
    async fn a_paused_source_does_not_end_the_connection() {
        let mut r = rig().await;
        r.send(b"one");
        let first = r.viewer.next().await.unwrap().unwrap();
        r.send(b"two");
        r.settle().await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        drop(first);
        r.settle().await;
        let second = next_group(&mut r.viewer).await;
        tokio::time::sleep(Duration::from_secs(3600)).await;
        assert!(!r.run.is_finished());
        drop(second);
        r.send(b"three");
        r.settle().await;
        let third = next_group(&mut r.viewer).await;
        assert_eq!(third.group_id, 2);
        assert_eq!((r.skipped(), r.run.is_finished()), (0, false));
    }
}
