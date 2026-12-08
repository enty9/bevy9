//! Pluggable datagram transport (`UdpNetTransport`, `MemoryNetTransport`) and deterministic `NetworkConditioner`.

use core::{cmp::Ordering, fmt};
use std::{
    collections::{BinaryHeap, HashMap},
    io::ErrorKind,
    net::{SocketAddr, UdpSocket},
    sync::{Arc, Mutex},
};

use crossbeam_channel::{unbounded, Receiver, Sender};

use crate::{config::ConditionerConfig, types::NetError};

/// Opaque transport endpoint address supporting both real UDP sockets and in-memory peers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TransportAddr {
    /// Standard IPv4/IPv6 UDP socket address.
    Udp(SocketAddr),
    /// Deterministic in-process endpoint ID inside a [`MemoryNetHub`].
    Memory(u64),
}

impl fmt::Display for TransportAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Udp(addr) => write!(f, "udp://{addr}"),
            Self::Memory(id) => write!(f, "mem://{id}"),
        }
    }
}

/// Non-blocking datagram transport abstraction used by [`crate::session::NetRuntime`].
pub trait NetTransport: Send + Sync {
    /// Local bound endpoint address.
    fn local_addr(&self) -> TransportAddr;
    /// Enqueues a datagram to `addr` at simulation/wall timestamp `now_secs`.
    fn send_to(&mut self, addr: TransportAddr, bytes: &[u8], now_secs: f64)
        -> Result<(), NetError>;
    /// Advances any delayed/conditioned outbound packets and delivers ready inbound datagrams.
    fn poll_recv(&mut self, now_secs: f64) -> Result<Vec<(TransportAddr, Vec<u8>)>, NetError>;
    /// Updates live synthetic impairment parameters (supported by conditioned transports).
    fn set_conditioner(&mut self, _config: ConditionerConfig) {}
    /// Returns active synthetic impairment parameters, if any.
    fn conditioner(&self) -> ConditionerConfig {
        ConditionerConfig::default()
    }
}

/// Real non-blocking UDP socket transport built on `std::net::UdpSocket`.
#[derive(Debug)]
pub struct UdpNetTransport {
    socket: UdpSocket,
    local_addr: SocketAddr,
    recv_buf: Vec<u8>,
}

impl UdpNetTransport {
    /// Binds a non-blocking UDP socket to `bind_addr` (e.g. `"127.0.0.1:0"` or `"0.0.0.0:7777"`).
    pub fn bind(bind_addr: &str) -> Result<Self, NetError> {
        let socket = UdpSocket::bind(bind_addr)?;
        socket.set_nonblocking(true)?;
        let local_addr = socket.local_addr()?;
        Ok(Self {
            socket,
            local_addr,
            recv_buf: vec![0_u8; 4096],
        })
    }

    /// Returns the actual bound UDP socket address (useful when binding port `0`).
    #[must_use]
    pub const fn socket_addr(&self) -> SocketAddr {
        self.local_addr
    }
}

impl NetTransport for UdpNetTransport {
    fn local_addr(&self) -> TransportAddr {
        TransportAddr::Udp(self.local_addr)
    }

    fn send_to(
        &mut self,
        addr: TransportAddr,
        bytes: &[u8],
        _now_secs: f64,
    ) -> Result<(), NetError> {
        let TransportAddr::Udp(sock_addr) = addr else {
            return Err(NetError::InvalidConfig(
                "UdpNetTransport requires a TransportAddr::Udp destination".into(),
            ));
        };
        match self.socket.send_to(bytes, sock_addr) {
            Ok(_) => Ok(()),
            Err(err) if err.kind() == ErrorKind::WouldBlock => Ok(()),
            Err(err) => Err(NetError::Io(err)),
        }
    }

    fn poll_recv(&mut self, _now_secs: f64) -> Result<Vec<(TransportAddr, Vec<u8>)>, NetError> {
        let mut out = Vec::new();
        loop {
            match self.socket.recv_from(&mut self.recv_buf) {
                Ok((len, src)) => {
                    out.push((TransportAddr::Udp(src), self.recv_buf[..len].to_vec()));
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::WouldBlock
                            | ErrorKind::ConnectionReset
                            | ErrorKind::Interrupted
                    ) =>
                {
                    break;
                }
                Err(err) => return Err(NetError::Io(err)),
            }
        }
        Ok(out)
    }
}

type MemoryInbox = HashMap<u64, Sender<(TransportAddr, Vec<u8>)>>;

/// Shared in-memory packet switch connecting multiple [`MemoryNetTransport`] endpoints.
#[derive(Debug, Clone, Default)]
pub struct MemoryNetHub {
    endpoints: Arc<Mutex<MemoryInbox>>,
    next_id: Arc<Mutex<u64>>,
}

impl MemoryNetHub {
    /// Creates a new empty in-memory packet hub.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a new endpoint on this hub and returns its [`MemoryNetTransport`].
    #[must_use]
    pub fn register_endpoint(&self) -> MemoryNetTransport {
        let id = {
            let mut next = self.next_id.lock().unwrap_or_else(|e| e.into_inner());
            *next += 1;
            *next
        };
        let (tx, rx) = unbounded();
        self.endpoints
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        MemoryNetTransport {
            id,
            hub: self.clone(),
            rx,
        }
    }

    fn deliver(&self, from: TransportAddr, to: u64, bytes: Vec<u8>) {
        if let Some(tx) = self
            .endpoints
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&to)
        {
            let _ = tx.send((from, bytes));
        }
    }

    fn unregister(&self, id: u64) {
        self.endpoints
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
    }
}

/// Zero-socket deterministic in-memory datagram endpoint attached to a [`MemoryNetHub`].
#[derive(Debug)]
pub struct MemoryNetTransport {
    id: u64,
    hub: MemoryNetHub,
    rx: Receiver<(TransportAddr, Vec<u8>)>,
}

impl Drop for MemoryNetTransport {
    fn drop(&mut self) {
        self.hub.unregister(self.id);
    }
}

impl NetTransport for MemoryNetTransport {
    fn local_addr(&self) -> TransportAddr {
        TransportAddr::Memory(self.id)
    }

    fn send_to(
        &mut self,
        addr: TransportAddr,
        bytes: &[u8],
        _now_secs: f64,
    ) -> Result<(), NetError> {
        let TransportAddr::Memory(target_id) = addr else {
            return Err(NetError::InvalidConfig(
                "MemoryNetTransport requires a TransportAddr::Memory destination".into(),
            ));
        };
        self.hub
            .deliver(TransportAddr::Memory(self.id), target_id, bytes.to_vec());
        Ok(())
    }

    fn poll_recv(&mut self, _now_secs: f64) -> Result<Vec<(TransportAddr, Vec<u8>)>, NetError> {
        let mut out = Vec::new();
        while let Ok(item) = self.rx.try_recv() {
            out.push(item);
        }
        Ok(out)
    }
}

#[derive(Debug, Clone)]
struct DelayedDatagram {
    deliver_at_secs: f64,
    seq: u64,
    addr: TransportAddr,
    bytes: Vec<u8>,
}

impl PartialEq for DelayedDatagram {
    fn eq(&self, other: &Self) -> bool {
        self.deliver_at_secs == other.deliver_at_secs && self.seq == other.seq
    }
}

impl Eq for DelayedDatagram {}

impl PartialOrd for DelayedDatagram {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DelayedDatagram {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap by earliest delivery timestamp.
        other
            .deliver_at_secs
            .total_cmp(&self.deliver_at_secs)
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

/// Deterministic `SplitMix64` PRNG for reproducible latency, jitter, loss, and duplication.
#[derive(Debug, Clone)]
struct SplitMix64(u64);

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Returns a uniform sample in `[0.0, 1.0)`.
    fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1_u32 << 24) as f32)
    }
}

/// Transport decorator injecting deterministic latency, jitter, reordering, packet loss, and duplicates.
pub struct ConditionedTransport<T: NetTransport> {
    inner: T,
    config: ConditionerConfig,
    rng: SplitMix64,
    next_seq: u64,
    outbound_queue: BinaryHeap<DelayedDatagram>,
}

impl<T: NetTransport> ConditionedTransport<T> {
    /// Wraps `inner` with synthetic impairment governed by `config`.
    #[must_use]
    pub fn new(inner: T, config: ConditionerConfig) -> Self {
        let seed = config.seed;
        Self {
            inner,
            config,
            rng: SplitMix64::new(seed),
            next_seq: 0,
            outbound_queue: BinaryHeap::new(),
        }
    }

    /// Flushes all delayed outbound packets whose scheduled release time `<= now_secs`.
    pub fn flush_ready(&mut self, now_secs: f64) -> Result<(), NetError> {
        while let Some(top) = self.outbound_queue.peek() {
            if top.deliver_at_secs > now_secs {
                break;
            }
            if let Some(pkt) = self.outbound_queue.pop() {
                self.inner.send_to(pkt.addr, &pkt.bytes, now_secs)?;
            }
        }
        Ok(())
    }

    fn schedule_outbound(&mut self, addr: TransportAddr, bytes: Vec<u8>, now_secs: f64) {
        let base_secs = f64::from(self.config.latency_ms) * 0.001;
        let jitter_secs = if self.config.jitter_ms > 0.0 {
            let signed = (f64::from(self.rng.next_f32()) * 2.0) - 1.0;
            signed * f64::from(self.config.jitter_ms) * 0.001
        } else {
            0.0
        };
        let delay = (base_secs + jitter_secs).max(0.0);
        self.next_seq = self.next_seq.wrapping_add(1);
        self.outbound_queue.push(DelayedDatagram {
            deliver_at_secs: now_secs + delay,
            seq: self.next_seq,
            addr,
            bytes,
        });
    }
}

impl<T: NetTransport> NetTransport for ConditionedTransport<T> {
    fn local_addr(&self) -> TransportAddr {
        self.inner.local_addr()
    }

    fn send_to(
        &mut self,
        addr: TransportAddr,
        bytes: &[u8],
        now_secs: f64,
    ) -> Result<(), NetError> {
        if !self.config.enabled {
            self.flush_ready(now_secs)?;
            return self.inner.send_to(addr, bytes, now_secs);
        }

        if self.config.packet_loss > 0.0 && self.rng.next_f32() < self.config.packet_loss {
            return Ok(());
        }

        if self.config.latency_ms <= 0.0 && self.config.jitter_ms <= 0.0 {
            self.inner.send_to(addr, bytes, now_secs)?;
            if self.config.duplicate_chance > 0.0
                && self.rng.next_f32() < self.config.duplicate_chance
            {
                self.inner.send_to(addr, bytes, now_secs)?;
            }
            return Ok(());
        }

        self.schedule_outbound(addr, bytes.to_vec(), now_secs);
        if self.config.duplicate_chance > 0.0
            && self.rng.next_f32() < self.config.duplicate_chance
        {
            self.schedule_outbound(addr, bytes.to_vec(), now_secs);
        }
        self.flush_ready(now_secs)
    }

    fn poll_recv(&mut self, now_secs: f64) -> Result<Vec<(TransportAddr, Vec<u8>)>, NetError> {
        self.flush_ready(now_secs)?;
        self.inner.poll_recv(now_secs)
    }

    fn set_conditioner(&mut self, config: ConditionerConfig) {
        if config.seed != self.config.seed {
            self.rng = SplitMix64::new(config.seed);
        }
        self.config = config;
    }

    fn conditioner(&self) -> ConditionerConfig {
        self.config
    }
}
