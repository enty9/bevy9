//! Per-peer packet sequencing, 32-bit selective ACKs, RTT/RTO estimation, reliable channels, and telemetry.

use std::collections::{BTreeMap, HashMap, VecDeque};

use crate::{
    types::{ChannelKind, NetError},
    wire::{
        decode_datagram, encode_datagram, split_fragments, FragmentReassembler, PacketHeader,
        FLAG_FRAGMENT, FLAG_HAS_RELIABLE_SEQ, NET_PROTOCOL_VERSION, PACKET_HEADER_BYTES,
    },
};

/// Returns `true` if sequence `a` is strictly newer than `b` in wrapping 32-bit sequence space.
#[must_use]
pub const fn seq_gt(a: u32, b: u32) -> bool {
    a != b && a.wrapping_sub(b) < (1_u32 << 31)
}

/// Snapshot of transport-level link health for a single peer.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PeerLinkMetrics {
    /// Smoothed round-trip time in milliseconds.
    pub rtt_ms: f32,
    /// RTT jitter estimate in milliseconds.
    pub jitter_ms: f32,
    /// Estimated packet loss fraction (`0.0..=1.0`).
    pub packet_loss: f32,
    /// Total datagrams transmitted.
    pub packets_sent: u64,
    /// Total datagrams received (checksum-valid).
    pub packets_received: u64,
    /// Total reliable datagram retransmissions.
    pub retransmissions: u64,
    /// Total raw bytes transmitted.
    pub bytes_sent: u64,
    /// Total raw bytes received.
    pub bytes_received: u64,
    /// Smoothed transmit throughput in bytes/sec.
    pub tx_bytes_per_sec: f32,
    /// Smoothed receive throughput in bytes/sec.
    pub rx_bytes_per_sec: f32,
}

#[derive(Debug, Clone)]
struct SentPacketRecord {
    seq: u32,
    sent_secs: f64,
    acked: bool,
    is_retransmit: bool,
}

#[derive(Debug, Clone)]
struct PendingReliableFragment {
    current_packet_seq: u32,
    last_sent_secs: f64,
    retransmits: u32,
    acked: bool,
    flags: u8,
    payload: Vec<u8>,
}

#[derive(Debug, Clone)]
struct PendingReliableMessage {
    channel: ChannelKind,
    fragments: Vec<PendingReliableFragment>,
}

type ReliableKey = (u8, u32);

struct RetransmitItem {
    key: ReliableKey,
    frag_idx: usize,
    channel: ChannelKind,
    flags: u8,
    payload: Vec<u8>,
}

/// Manages sequence numbers, selective ACKs, RTT/RTO, retransmission, and fragmentation for one peer.
#[derive(Debug)]
pub struct PeerReliability {
    mtu_bytes: u16,
    next_packet_seq: u32,
    next_fragment_msg_id: u32,
    next_ordered_send_seq: u32,
    next_unordered_send_seq: u32,

    has_remote_seq: bool,
    remote_ack: u32,
    remote_ack_bits: u32,

    sent_history: VecDeque<SentPacketRecord>,
    in_flight_reliable: BTreeMap<ReliableKey, PendingReliableMessage>,
    packet_to_reliable: HashMap<u32, (ReliableKey, usize)>,

    reassembler: FragmentReassembler,
    next_expected_ordered_seq: u32,
    ordered_receive_buffer: BTreeMap<u32, Vec<u8>>,
    unordered_received_seqs: VecDeque<u32>,

    smoothed_rtt_secs: f64,
    rtt_variance_secs: f64,
    has_rtt_sample: bool,

    window_start_secs: f64,
    window_tx_bytes: u64,
    window_rx_bytes: u64,
    /// Accumulated link health metrics.
    pub metrics: PeerLinkMetrics,
}

impl PeerReliability {
    const SENT_HISTORY_CAP: usize = 256;
    const UNORDERED_DEDUP_CAP: usize = 512;
    const MAX_ORDERED_BUFFER: usize = 256;
    const MAX_RETRANSMITS: u32 = 16;

    /// Creates a new peer reliability state machine bounded by `mtu_bytes`.
    #[must_use]
    pub fn new(mtu_bytes: u16, now_secs: f64) -> Self {
        Self {
            mtu_bytes: mtu_bytes.max(512),
            next_packet_seq: 1,
            next_fragment_msg_id: 1,
            next_ordered_send_seq: 1,
            next_unordered_send_seq: 1,
            has_remote_seq: false,
            remote_ack: 0,
            remote_ack_bits: 0,
            sent_history: VecDeque::with_capacity(Self::SENT_HISTORY_CAP),
            in_flight_reliable: BTreeMap::new(),
            packet_to_reliable: HashMap::new(),
            reassembler: FragmentReassembler::default(),
            next_expected_ordered_seq: 1,
            ordered_receive_buffer: BTreeMap::new(),
            unordered_received_seqs: VecDeque::with_capacity(Self::UNORDERED_DEDUP_CAP),
            smoothed_rtt_secs: 0.05,
            rtt_variance_secs: 0.02,
            has_rtt_sample: false,
            window_start_secs: now_secs,
            window_tx_bytes: 0,
            window_rx_bytes: 0,
            metrics: PeerLinkMetrics::default(),
        }
    }

    /// Current retransmission timeout (RFC 6298 style, clamped to `[50ms, 1.5s]`).
    #[must_use]
    pub fn rto_secs(&self) -> f64 {
        (self.smoothed_rtt_secs + 4.0 * self.rtt_variance_secs).clamp(0.05, 1.5)
    }

    /// Number of logical reliable messages still awaiting acknowledgment.
    #[must_use]
    pub fn in_flight_reliable_count(&self) -> usize {
        self.in_flight_reliable.len()
    }

    /// Encodes a logical message onto `channel`, splitting into MTU-safe datagrams.
    pub fn send_message(
        &mut self,
        channel: ChannelKind,
        logical_payload: &[u8],
        now_secs: f64,
    ) -> Result<Vec<Vec<u8>>, NetError> {
        let max_payload = usize::from(self.mtu_bytes).saturating_sub(PACKET_HEADER_BYTES);
        let (reliable_key, encoded_logical, base_flags) = match channel {
            ChannelKind::Unreliable => (None, logical_payload.to_vec(), 0_u8),
            ChannelKind::ReliableOrdered => {
                let seq = self.next_ordered_send_seq;
                self.next_ordered_send_seq = self.next_ordered_send_seq.wrapping_add(1);
                let mut prefixed = Vec::with_capacity(4 + logical_payload.len());
                prefixed.extend_from_slice(&seq.to_le_bytes());
                prefixed.extend_from_slice(logical_payload);
                (Some(seq), prefixed, FLAG_HAS_RELIABLE_SEQ)
            }
            ChannelKind::ReliableUnordered => {
                let seq = self.next_unordered_send_seq;
                self.next_unordered_send_seq = self.next_unordered_send_seq.wrapping_add(1);
                let mut prefixed = Vec::with_capacity(4 + logical_payload.len());
                prefixed.extend_from_slice(&seq.to_le_bytes());
                prefixed.extend_from_slice(logical_payload);
                (Some(seq), prefixed, FLAG_HAS_RELIABLE_SEQ)
            }
        };

        let msg_id = self.next_fragment_msg_id;
        self.next_fragment_msg_id = self.next_fragment_msg_id.wrapping_add(1);
        let pieces = split_fragments(msg_id, &encoded_logical, max_payload)?;

        let mut datagrams = Vec::with_capacity(pieces.len());
        let mut pending_frags = Vec::with_capacity(pieces.len());

        // Key in-flight reliable messages by `(channel, seq)` so ordered and unordered streams
        // never collide even across 32-bit sequence wraparound.
        let map_key = reliable_key.map(|seq| (channel as u8, seq));

        for (frag_idx, (is_frag, frag_payload)) in pieces.into_iter().enumerate() {
            let packet_seq = self.alloc_packet_seq();
            let flags = base_flags | if is_frag { FLAG_FRAGMENT } else { 0 };
            let datagram = self.build_datagram(packet_seq, channel, flags, &frag_payload, now_secs, false)?;
            datagrams.push(datagram);

            if let Some(key) = map_key {
                self.packet_to_reliable.insert(packet_seq, (key, frag_idx));
                pending_frags.push(PendingReliableFragment {
                    current_packet_seq: packet_seq,
                    last_sent_secs: now_secs,
                    retransmits: 0,
                    acked: false,
                    flags,
                    payload: frag_payload,
                });
            }
        }

        if let Some(key) = map_key {
            self.in_flight_reliable.insert(
                key,
                PendingReliableMessage {
                    channel,
                    fragments: pending_frags,
                },
            );
        }

        Ok(datagrams)
    }

    /// Generates retransmission datagrams for any unacknowledged reliable fragments past RTO.
    pub fn poll_retransmissions(&mut self, now_secs: f64) -> Result<Vec<Vec<u8>>, NetError> {
        let rto = self.rto_secs();
        let mut to_resend: Vec<RetransmitItem> = Vec::new();
        let mut expired_keys = Vec::new();

        for (&key, msg) in &self.in_flight_reliable {
            for (frag_idx, frag) in msg.fragments.iter().enumerate() {
                if frag.acked {
                    continue;
                }
                if frag.retransmits >= Self::MAX_RETRANSMITS {
                    expired_keys.push(key);
                    break;
                }
                let backoff = rto * (1.0 + 0.25 * f64::from(frag.retransmits.min(6)));
                if now_secs - frag.last_sent_secs >= backoff {
                    to_resend.push(RetransmitItem {
                        key,
                        frag_idx,
                        channel: msg.channel,
                        flags: frag.flags,
                        payload: frag.payload.clone(),
                    });
                }
            }
        }

        for key in expired_keys {
            self.in_flight_reliable.remove(&key);
            self.packet_to_reliable.retain(|_, (k, _)| *k != key);
        }

        let mut datagrams = Vec::with_capacity(to_resend.len());
        for item in to_resend {
            let new_seq = self.alloc_packet_seq();
            let datagram = self.build_datagram(
                new_seq,
                item.channel,
                item.flags,
                &item.payload,
                now_secs,
                true,
            )?;
            if let Some(msg) = self.in_flight_reliable.get_mut(&item.key)
                && let Some(frag) = msg.fragments.get_mut(item.frag_idx)
            {
                frag.current_packet_seq = new_seq;
                frag.last_sent_secs = now_secs;
                frag.retransmits += 1;
                self.packet_to_reliable
                    .insert(new_seq, (item.key, item.frag_idx));
                self.metrics.retransmissions += 1;
            }
            datagrams.push(datagram);
        }

        self.refresh_rates(now_secs);
        Ok(datagrams)
    }

    /// Processes a raw incoming datagram, updating ACKs/RTT and returning 0+ ready logical payloads.
    pub fn receive_datagram(
        &mut self,
        datagram: &[u8],
        now_secs: f64,
    ) -> Result<Vec<(ChannelKind, Vec<u8>)>, NetError> {
        let (header, payload) = decode_datagram(datagram)?;
        if header.packet_seq == 0 {
            return Err(NetError::Wire("packet_seq 0 is reserved".into()));
        }
        self.metrics.packets_received += 1;
        self.metrics.bytes_received += datagram.len() as u64;
        self.window_rx_bytes += datagram.len() as u64;

        self.record_remote_seq(header.packet_seq);
        self.process_acks(header.ack, header.ack_bits, now_secs);
        self.refresh_rates(now_secs);

        let logical = if (header.flags & FLAG_FRAGMENT) != 0 {
            let Some(assembled) = self.reassembler.push_fragment(payload, now_secs)? else {
                return Ok(Vec::new());
            };
            assembled
        } else {
            payload.to_vec()
        };

        let mut ready = Vec::new();
        match header.channel {
            ChannelKind::Unreliable => {
                ready.push((ChannelKind::Unreliable, logical));
            }
            ChannelKind::ReliableOrdered => {
                if logical.len() < 4 || (header.flags & FLAG_HAS_RELIABLE_SEQ) == 0 {
                    return Err(NetError::Wire("reliable ordered message missing seq".into()));
                }
                let seq = u32::from_le_bytes([logical[0], logical[1], logical[2], logical[3]]);
                let body = logical[4..].to_vec();
                if seq == self.next_expected_ordered_seq {
                    ready.push((ChannelKind::ReliableOrdered, body));
                    self.next_expected_ordered_seq = self.next_expected_ordered_seq.wrapping_add(1);
                    while let Some(queued) =
                        self.ordered_receive_buffer.remove(&self.next_expected_ordered_seq)
                    {
                        ready.push((ChannelKind::ReliableOrdered, queued));
                        self.next_expected_ordered_seq =
                            self.next_expected_ordered_seq.wrapping_add(1);
                    }
                } else {
                    let ahead = seq.wrapping_sub(self.next_expected_ordered_seq);
                    if ahead > 0
                        && ahead <= Self::MAX_ORDERED_BUFFER as u32
                        && self.ordered_receive_buffer.len() < Self::MAX_ORDERED_BUFFER
                    {
                        self.ordered_receive_buffer.entry(seq).or_insert(body);
                    }
                }
            }
            ChannelKind::ReliableUnordered => {
                if logical.len() < 4 || (header.flags & FLAG_HAS_RELIABLE_SEQ) == 0 {
                    return Err(NetError::Wire(
                        "reliable unordered message missing seq".into(),
                    ));
                }
                let seq = u32::from_le_bytes([logical[0], logical[1], logical[2], logical[3]]);
                if !self.unordered_received_seqs.contains(&seq) {
                    if self.unordered_received_seqs.len() >= Self::UNORDERED_DEDUP_CAP {
                        self.unordered_received_seqs.pop_front();
                    }
                    self.unordered_received_seqs.push_back(seq);
                    ready.push((ChannelKind::ReliableUnordered, logical[4..].to_vec()));
                }
            }
        }

        Ok(ready)
    }

    fn alloc_packet_seq(&mut self) -> u32 {
        let seq = self.next_packet_seq;
        self.next_packet_seq = self.next_packet_seq.wrapping_add(1);
        if self.next_packet_seq == 0 {
            self.next_packet_seq = 1;
        }
        seq
    }

    fn build_datagram(
        &mut self,
        packet_seq: u32,
        channel: ChannelKind,
        flags: u8,
        payload: &[u8],
        now_secs: f64,
        is_retransmit: bool,
    ) -> Result<Vec<u8>, NetError> {
        let header = PacketHeader {
            version: NET_PROTOCOL_VERSION,
            packet_seq,
            ack: self.remote_ack,
            ack_bits: self.remote_ack_bits,
            channel,
            flags,
            checksum: 0,
            payload_len: 0,
        };
        let bytes = encode_datagram(header, payload, self.mtu_bytes)?;
        if self.sent_history.len() >= Self::SENT_HISTORY_CAP
            && let Some(evicted) = self.sent_history.pop_front()
        {
            self.packet_to_reliable.remove(&evicted.seq);
        }
        self.sent_history.push_back(SentPacketRecord {
            seq: packet_seq,
            sent_secs: now_secs,
            acked: false,
            is_retransmit,
        });
        self.metrics.packets_sent += 1;
        self.metrics.bytes_sent += bytes.len() as u64;
        self.window_tx_bytes += bytes.len() as u64;
        Ok(bytes)
    }

    fn record_remote_seq(&mut self, seq: u32) {
        if !self.has_remote_seq {
            self.has_remote_seq = true;
            self.remote_ack = seq;
            self.remote_ack_bits = 0;
            return;
        }
        if seq == self.remote_ack {
            return;
        }
        if seq_gt(seq, self.remote_ack) {
            let diff = seq.wrapping_sub(self.remote_ack);
            if diff <= 32 {
                let shifted = self.remote_ack_bits.checked_shl(diff).unwrap_or(0);
                self.remote_ack_bits = shifted | (1_u32 << (diff - 1));
            } else {
                self.remote_ack_bits = 0;
            }
            self.remote_ack = seq;
        } else {
            let diff = self.remote_ack.wrapping_sub(seq);
            if (1..=32).contains(&diff) {
                self.remote_ack_bits |= 1_u32 << (diff - 1);
            }
        }
    }

    fn process_acks(&mut self, ack: u32, ack_bits: u32, now_secs: f64) {
        if ack == 0 {
            return;
        }
        let mut newly_acked = Vec::new();
        for rec in &mut self.sent_history {
            if rec.acked {
                continue;
            }
            let is_acked = if rec.seq == ack {
                true
            } else if seq_gt(ack, rec.seq) {
                let diff = ack.wrapping_sub(rec.seq);
                (1..=32).contains(&diff) && ((ack_bits >> (diff - 1)) & 1) != 0
            } else {
                false
            };
            if is_acked {
                rec.acked = true;
                newly_acked.push((rec.seq, rec.sent_secs, rec.is_retransmit));
            }
        }

        for (seq, sent_secs, is_retransmit) in newly_acked {
            if !is_retransmit && now_secs >= sent_secs {
                let sample = (now_secs - sent_secs).clamp(0.0, 10.0);
                if !self.has_rtt_sample {
                    self.smoothed_rtt_secs = sample;
                    self.rtt_variance_secs = sample * 0.5;
                    self.has_rtt_sample = true;
                } else {
                    let err = (sample - self.smoothed_rtt_secs).abs();
                    self.rtt_variance_secs = 0.75 * self.rtt_variance_secs + 0.25 * err;
                    self.smoothed_rtt_secs = 0.875 * self.smoothed_rtt_secs + 0.125 * sample;
                }
                self.metrics.rtt_ms = (self.smoothed_rtt_secs * 1000.0) as f32;
                self.metrics.jitter_ms = (self.rtt_variance_secs * 1000.0) as f32;
            }

            if let Some((key, frag_idx)) = self.packet_to_reliable.remove(&seq) {
                let mut completed = false;
                if let Some(msg) = self.in_flight_reliable.get_mut(&key) {
                    if let Some(frag) = msg.fragments.get_mut(frag_idx) {
                        frag.acked = true;
                    }
                    completed = msg.fragments.iter().all(|f| f.acked);
                }
                if completed {
                    self.in_flight_reliable.remove(&key);
                    self.packet_to_reliable.retain(|_, (k, _)| *k != key);
                }
            }
        }

        // Update loss estimate across packets old enough to have been acknowledged.
        let loss_cutoff = self.rto_secs() * 1.25;
        let mut eligible = 0_u32;
        let mut lost = 0_u32;
        for rec in self.sent_history.iter().rev().take(64) {
            if rec.acked || now_secs - rec.sent_secs >= loss_cutoff {
                eligible += 1;
                if !rec.acked {
                    lost += 1;
                }
            }
        }
        if eligible > 0 {
            self.metrics.packet_loss = lost as f32 / eligible as f32;
        }
    }

    fn refresh_rates(&mut self, now_secs: f64) {
        let elapsed = now_secs - self.window_start_secs;
        if elapsed >= 0.5 {
            self.metrics.tx_bytes_per_sec = (self.window_tx_bytes as f64 / elapsed) as f32;
            self.metrics.rx_bytes_per_sec = (self.window_rx_bytes as f64 / elapsed) as f32;
            self.window_tx_bytes = 0;
            self.window_rx_bytes = 0;
            self.window_start_secs = now_secs;
        }
    }
}
