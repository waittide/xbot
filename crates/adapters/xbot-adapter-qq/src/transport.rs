use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use dashmap::DashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::error::{NtqqError, Result};
use crate::frame::SsoPacket;

pub const MSF_HOST_IPV4: &str = "msfwifi.3g.qq.com:8080";
pub const MSF_HOST_IPV6: &str = "msfwifiv6.3g.qq.com:14000";
const MAX_TCP_FRAME_LEN: usize = 64 * 1024 * 1024;

pub enum TransportEvent {
    Frame(Vec<u8>),
    Closed(&'static str),
}

pub struct MsfTransport {
    outbound_tx: mpsc::Sender<Vec<u8>>,
    shutdown_tx: broadcast::Sender<()>,
    pending: Arc<DashMap<i32, oneshot::Sender<SsoPacket>>>,
    seq: AtomicI32,
}

impl MsfTransport {
    pub async fn connect(addr: &str) -> Result<(Arc<Self>, mpsc::Receiver<TransportEvent>)> {
        let stream = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(addr))
            .await
            .map_err(|_| NtqqError::Timeout(format!("TCP connect to {addr}")))??;
        let _ = stream.set_nodelay(true);
        let (mut reader, mut writer) = stream.into_split();

        let (outbound_tx, mut outbound_rx) = mpsc::channel::<Vec<u8>>(256);
        let (event_tx, event_rx) = mpsc::channel::<TransportEvent>(256);
        let (shutdown_tx, _) = broadcast::channel::<()>(4);

        let mut shut_writer = shutdown_tx.subscribe();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shut_writer.recv() => break,
                    maybe_pkt = outbound_rx.recv() => {
                        match maybe_pkt {
                            Some(pkt) => {
                                if writer.write_all(&pkt).await.is_err() {
                                    break;
                                }
                            }
                            None => break,
                        }
                    }
                }
            }
        });

        let mut shut_reader = shutdown_tx.subscribe();
        tokio::spawn(async move {
            let mut len_buf = [0u8; 4];
            loop {
                tokio::select! {
                    _ = shut_reader.recv() => break,
                    res = reader.read_exact(&mut len_buf) => {
                        if res.is_err() {
                            let _ = event_tx.send(TransportEvent::Closed("TCP stream closed")).await;
                            break;
                        }
                        let total_len = u32::from_be_bytes(len_buf) as usize;
                        if !(14..=MAX_TCP_FRAME_LEN).contains(&total_len) {
                            let _ = event_tx.send(TransportEvent::Closed("invalid TCP frame length")).await;
                            break;
                        }
                        let mut frame = vec![0u8; total_len];
                        frame[..4].copy_from_slice(&len_buf);
                        if reader.read_exact(&mut frame[4..]).await.is_err() {
                            let _ = event_tx.send(TransportEvent::Closed("EOF reading frame body")).await;
                            break;
                        }
                        if event_tx.send(TransportEvent::Frame(frame)).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });

        let tr = Arc::new(Self {
            outbound_tx,
            shutdown_tx,
            pending: Arc::new(DashMap::new()),
            seq: AtomicI32::new(5_000_000),
        });
        Ok((tr, event_rx))
    }

    pub fn subscribe_shutdown(&self) -> broadcast::Receiver<()> {
        self.shutdown_tx.subscribe()
    }

    pub fn next_seq(&self) -> i32 {
        self.seq
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                let next = if cur >= 9_900_000 { 5_000_000 } else { cur + 1 };
                Some(next)
            })
            .unwrap_or(5_000_000)
    }

    pub async fn send_raw(&self, frame: Vec<u8>) -> Result<()> {
        self.outbound_tx
            .send(frame)
            .await
            .map_err(|_| NtqqError::Closed("writer task closed".to_string()))
    }

    pub fn dispatch_packet(&self, pkt: SsoPacket) -> Option<SsoPacket> {
        if let Some((_, waiter)) = self.pending.remove(&pkt.sequence) {
            let _ = waiter.send(pkt);
            None
        } else {
            Some(pkt)
        }
    }

    pub async fn request(
        &self,
        seq: i32,
        command: &str,
        frame: Vec<u8>,
        timeout: Duration,
    ) -> Result<SsoPacket> {
        let (wait_tx, wait_rx) = oneshot::channel();
        self.pending.insert(seq, wait_tx);

        if let Err(e) = self.outbound_tx.send(frame).await {
            self.pending.remove(&seq);
            return Err(NtqqError::Closed(format!("send failed: {e}")));
        }

        let pkt = match tokio::time::timeout(timeout, wait_rx).await {
            Ok(Ok(pkt)) => pkt,
            Ok(Err(_)) => {
                return Err(NtqqError::Closed(format!(
                    "connection closed waiting for {command}"
                )));
            }
            Err(_) => {
                self.pending.remove(&seq);
                return Err(NtqqError::Timeout(command.to_string()));
            }
        };

        if pkt.ret_code != 0 {
            return Err(NtqqError::Sso {
                code: pkt.ret_code,
                command: command.to_string(),
                extra: pkt.extra,
            });
        }

        Ok(pkt)
    }

    pub fn close(&self) {
        let _ = self.shutdown_tx.send(());
        self.pending.clear();
    }
}
