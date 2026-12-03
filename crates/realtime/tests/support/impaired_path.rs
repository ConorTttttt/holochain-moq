//! Test-only UDP forwarding for the slow viewer's real QUIC connection.

use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::UdpSocket, task::JoinHandle, time::Instant};

const LATENCY: Duration = Duration::from_millis(10);
const DOWNSTREAM_BITS_PER_SECOND: f64 = 4_000_000.0;
const MAX_QUEUED_PACKETS: usize = 64;
const LOSS_INTERVAL: u64 = 100;

#[derive(Clone, Copy, Debug, Default)]
pub struct PathStats {
    received: u64,
    delivered: u64,
    dropped: u64,
    pub intentional_loss: u64,
    pub queue_peak: usize,
    pub max_queued_bytes: usize,
}

pub struct ImpairedPath {
    pub addr: SocketAddr,
    stats: Arc<Mutex<PathStats>>,
    task: JoinHandle<()>,
}

impl ImpairedPath {
    pub async fn start(publisher: SocketAddr) -> Self {
        let front = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let upstream = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        upstream.connect(publisher).await.unwrap();
        let addr = front.local_addr().unwrap();
        let stats = Arc::new(Mutex::new(PathStats::default()));
        let task_stats = stats.clone();
        let task = tokio::spawn(async move {
            let mut client = None;
            let mut requests = vec![0; 65_536];
            let mut responses = vec![0; 65_536];
            let mut pending = VecDeque::<(Instant, Vec<u8>)>::new();
            let mut queued_bytes = 0;
            let mut last_due = Instant::now();

            loop {
                let deadline = pending.front().map(|(due, _)| *due);
                tokio::select! {
                    request = front.recv_from(&mut requests) => {
                        let (len, address) = request.unwrap();
                        if *client.get_or_insert(address) == address {
                            upstream.send(&requests[..len]).await.unwrap();
                        }
                    }
                    response = upstream.recv(&mut responses) => {
                        let len = response.unwrap();
                        let mut stats = task_stats.lock().unwrap();
                        stats.received += 1;
                        if stats.received % LOSS_INTERVAL == 0 {
                            stats.intentional_loss += 1;
                        } else if pending.len() == MAX_QUEUED_PACKETS {
                            stats.dropped += 1;
                        } else {
                            let transmit = Duration::from_secs_f64(len as f64 * 8.0 / DOWNSTREAM_BITS_PER_SECOND);
                            last_due = (Instant::now() + LATENCY).max(last_due) + transmit;
                            pending.push_back((last_due, responses[..len].to_vec()));
                            queued_bytes += len;
                            stats.queue_peak = stats.queue_peak.max(pending.len());
                            stats.max_queued_bytes = stats.max_queued_bytes.max(queued_bytes);
                        }
                    }
                    () = async { tokio::time::sleep_until(deadline.unwrap()).await }, if deadline.is_some() => {
                        let (_, bytes) = pending.pop_front().unwrap();
                        queued_bytes -= bytes.len();
                        if let Some(address) = client {
                            front.send_to(&bytes, address).await.unwrap();
                            task_stats.lock().unwrap().delivered += 1;
                        }
                    }
                }
            }
        });
        Self { addr, stats, task }
    }

    pub fn stats(&self) -> PathStats {
        *self.stats.lock().unwrap()
    }
}

impl Drop for ImpairedPath {
    fn drop(&mut self) {
        self.task.abort();
        eprintln!("slow downstream UDP path: {:?}", self.stats());
    }
}
