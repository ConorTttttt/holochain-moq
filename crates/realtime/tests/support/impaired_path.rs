//! Disposable, deterministic loopback UDP impairment proxy for real QUIC/MoQ tests.
//!
//! Runs completely in-process on ephemeral loopback UDP sockets with zero OS
//! privileges and zero impact on host networking or conductors. Records exact
//! forwarded and dropped datagram counters so tests can prove traffic traversed
//! the impaired path and never silently bypassed it.

use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::UdpSocket, task::JoinHandle, time::Instant};

#[derive(Clone, Copy, Debug)]
pub struct ImpairmentConfig {
    /// Base one-way delay applied to downstream (publisher -> subscriber) packets.
    pub latency: Duration,
    /// Deterministic jitter range `0..=jitter` added to `latency`.
    pub jitter: Duration,
    /// Drop every Nth downstream packet (`Some(20)` = 5% deterministic loss).
    pub loss_every: Option<u64>,
    /// Optional downstream bandwidth cap in bits per second (serializes packet pacing).
    pub downstream_bits_per_second: Option<f64>,
    /// Maximum packets buffered in the downstream delay queue.
    pub max_queued_packets: usize,
}

impl Default for ImpairmentConfig {
    fn default() -> Self {
        Self {
            latency: Duration::ZERO,
            jitter: Duration::ZERO,
            loss_every: None,
            downstream_bits_per_second: None,
            max_queued_packets: 256,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PathStats {
    pub packets_in_downstream: u64,
    pub packets_in_upstream: u64,
    pub packets_forwarded_downstream: u64,
    pub packets_forwarded_upstream: u64,
    pub bytes_forwarded_downstream: u64,
    pub bytes_forwarded_upstream: u64,
    pub packets_dropped_loss: u64,
    pub packets_dropped_blackout_downstream: u64,
    pub packets_dropped_blackout_upstream: u64,
    pub packets_dropped_queue_overflow: u64,
    pub queue_peak: usize,
    pub max_queued_bytes: usize,
}

#[derive(Default)]
struct BlackoutState {
    downstream: bool,
    upstream: bool,
}

pub struct ImpairedUdpProxy {
    pub addr: SocketAddr,
    stats: Arc<Mutex<PathStats>>,
    #[allow(dead_code)]
    blackout: Arc<Mutex<BlackoutState>>,
    task: JoinHandle<()>,
}

impl ImpairedUdpProxy {
    pub async fn start(publisher: SocketAddr, cfg: ImpairmentConfig) -> Self {
        let front = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let upstream = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        upstream.connect(publisher).await.unwrap();
        let addr = front.local_addr().unwrap();

        let stats = Arc::new(Mutex::new(PathStats::default()));
        let blackout = Arc::new(Mutex::new(BlackoutState::default()));
        let task_stats = stats.clone();
        let task_blackout = blackout.clone();

        let task = tokio::spawn(async move {
            let mut client: Option<SocketAddr> = None;
            let mut req_buf = vec![0u8; 65_536];
            let mut resp_buf = vec![0u8; 65_536];
            let mut pending: VecDeque<(Instant, Vec<u8>)> = VecDeque::new();
            let mut queued_bytes: usize = 0;
            let mut last_due = Instant::now();
            let mut prng: u64 = 0x9e37_79b9_7f4a_7c15;

            loop {
                let next_release = pending.front().map(|(at, _)| *at);
                tokio::select! {
                    biased;
                    _ = async {
                        if let Some(at) = next_release {
                            tokio::time::sleep_until(at).await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                    } => {
                        if let Some((_, packet)) = pending.pop_front() {
                            queued_bytes = queued_bytes.saturating_sub(packet.len());
                            if let Some(peer) = client {
                                let down_blackout = task_blackout.lock().unwrap().downstream;
                                if down_blackout {
                                    task_stats.lock().unwrap().packets_dropped_blackout_downstream += 1;
                                } else if front.send_to(&packet, peer).await.is_ok() {
                                    let mut s = task_stats.lock().unwrap();
                                    s.packets_forwarded_downstream += 1;
                                    s.bytes_forwarded_downstream += packet.len() as u64;
                                }
                            }
                        }
                    }
                    res = front.recv_from(&mut req_buf) => {
                        let Ok((len, peer)) = res else { break };
                        client = Some(peer);
                        let up_blackout = {
                            let mut s = task_stats.lock().unwrap();
                            s.packets_in_upstream += 1;
                            task_blackout.lock().unwrap().upstream
                        };
                        if up_blackout {
                            task_stats.lock().unwrap().packets_dropped_blackout_upstream += 1;
                            continue;
                        }
                        if upstream.send(&req_buf[..len]).await.is_ok() {
                            let mut s = task_stats.lock().unwrap();
                            s.packets_forwarded_upstream += 1;
                            s.bytes_forwarded_upstream += len as u64;
                        }
                    }
                    res = upstream.recv(&mut resp_buf) => {
                        let Ok(len) = res else { break };
                        let (packet_no, down_blackout) = {
                            let mut s = task_stats.lock().unwrap();
                            s.packets_in_downstream += 1;
                            (s.packets_in_downstream, task_blackout.lock().unwrap().downstream)
                        };
                        if down_blackout {
                            task_stats.lock().unwrap().packets_dropped_blackout_downstream += 1;
                            continue;
                        }
                        if cfg.loss_every.is_some_and(|n| n > 0 && packet_no % n == 0) {
                            task_stats.lock().unwrap().packets_dropped_loss += 1;
                            continue;
                        }
                        if cfg.latency.is_zero()
                            && cfg.jitter.is_zero()
                            && cfg.downstream_bits_per_second.is_none()
                        {
                            if let Some(peer) = client {
                                if front.send_to(&resp_buf[..len], peer).await.is_ok() {
                                    let mut s = task_stats.lock().unwrap();
                                    s.packets_forwarded_downstream += 1;
                                    s.bytes_forwarded_downstream += len as u64;
                                }
                            }
                            continue;
                        }
                        if pending.len() >= cfg.max_queued_packets {
                            task_stats.lock().unwrap().packets_dropped_queue_overflow += 1;
                            continue;
                        }
                        let jitter_delay = if cfg.jitter.is_zero() {
                            Duration::ZERO
                        } else {
                            // Deterministic xorshift64*
                            prng ^= prng >> 12;
                            prng ^= prng << 25;
                            prng ^= prng >> 27;
                            let val = prng.wrapping_mul(0x2545_f491_4f6c_dd1d);
                            let max_us = cfg.jitter.as_micros().max(1) as u64;
                            Duration::from_micros(val % max_us)
                        };
                        let transmit = cfg
                            .downstream_bits_per_second
                            .filter(|bps| *bps > 0.0)
                            .map_or(Duration::ZERO, |bps| {
                                Duration::from_secs_f64(len as f64 * 8.0 / bps)
                            });
                        let release =
                            (Instant::now() + cfg.latency + jitter_delay).max(last_due) + transmit;
                        last_due = release;
                        pending.push_back((release, resp_buf[..len].to_vec()));
                        queued_bytes += len;
                        let depth = pending.len();
                        let mut s = task_stats.lock().unwrap();
                        if depth > s.queue_peak {
                            s.queue_peak = depth;
                        }
                        if queued_bytes > s.max_queued_bytes {
                            s.max_queued_bytes = queued_bytes;
                        }
                    }
                }
            }
        });

        Self {
            addr,
            stats,
            blackout,
            task,
        }
    }

    #[allow(dead_code)]
    pub fn set_blackout(&self, downstream: bool, upstream: bool) {
        let mut b = self.blackout.lock().unwrap();
        b.downstream = downstream;
        b.upstream = upstream;
    }

    pub fn stats(&self) -> PathStats {
        *self.stats.lock().unwrap()
    }
}

impl Drop for ImpairedUdpProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}
