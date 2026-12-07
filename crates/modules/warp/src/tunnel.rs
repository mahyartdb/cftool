//! Tier-2 WARP measurement: a real userspace WireGuard tunnel per endpoint.
//!
//! `boringtun::noise::Tunn` is a pure state machine, so the tunnel is one task
//! owning a UDP socket, the `Tunn`, and the IP demux: no TUN driver, no admin.
//! WARP carries its client id in the three `reserved` bytes of WireGuard's
//! little-endian u32 message type: the type byte is followed by the reserved
//! field, so the id overwrites bytes 1..4 in place and the packet keeps its
//! length. Inserting the id after the type byte instead would shift every
//! field and produce a packet the server silently drops.
use std::collections::{BTreeMap, HashMap};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use boringtun::noise::{Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use tokio::net::UdpSocket;
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::finding::{TORN_DOWN_BIT, WarpFinding};
use crate::identity::Identity;
use crate::meta::{self, MetaInfo};
use crate::options::WarpOptions;
use crate::probe::decode_key;

/// WARP data-plane MTU.
pub const MTU: usize = 1280;
/// The tunnel's inner client address (WARP's fixed /32).
pub const INNER_SRC: Ipv4Addr = Ipv4Addr::new(172, 16, 0, 2);
/// Echo target inside the tunnel.
pub const ECHO_TARGET: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);
/// Meta host, resolved on the host side and reached through the tunnel.
pub const META_HOST: &str = "speed.cloudflare.com";

const IPV4_PROTO_ICMP: u8 = 1;
const IPV4_PROTO_TCP: u8 = 6;
const ICMP_ECHO_REQUEST: u8 = 8;
const ICMP_ECHO_REPLY: u8 = 0;
const ECHO_PAYLOAD: usize = 56;
/// Echoes per burst and the gap between them (warpscout's `-P` burst).
const ECHO_BURST: u16 = 10;
const ECHO_GAP: Duration = Duration::from_millis(100);
const ECHO_ID: u16 = 0x5a;
/// Largest TCP payload a 1280-byte tunnel carries.
const TCP_MSS: usize = MTU - 20 - 20;
/// Advertised receive window: the largest a TCP header can carry.
const TCP_WINDOW: u16 = u16::MAX;
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
/// Ceiling for one endpoint's whole tier-2 pass. The echo burst takes about a
/// second; the rest is the TLS exchange, which through a lossy tunnel costs a
/// round trip per retransmission.
const MEASURE_CAP: Duration = Duration::from_secs(40);
/// How long one echo waits for its reply.
const IO_WAIT: Duration = Duration::from_secs(3);
/// How long one TCP read waits for a segment. A TLS exchange is several round
/// trips, and through a lossy tunnel each retransmission costs another one, so
/// this is several times the echo wait.
const TCP_WAIT: Duration = Duration::from_secs(8);

/// Consecutive unanswered echoes at the end of the burst that mark a tunnel as
/// torn down: a DPI kill stops the flow outright, so the tail goes silent.
const TEARDOWN_RUN: usize = 3;

/// One endpoint's tier-2 measurement.
#[derive(Clone, Debug, Default)]
pub struct TunnelReport {
    /// Mean in-tunnel RTT to 1.1.1.1 in microseconds; None if no echo answered.
    pub tun_rtt_us: Option<u32>,
    /// Percent of the echo burst that was lost, 0.0..=100.0.
    pub loss_pct: f64,
    /// True when the burst ends in >= 3 consecutive losses (DPI kill signature).
    pub torn_down: bool,
    /// Meta fetch result through the tunnel.
    pub meta: Option<MetaInfo>,
    /// Why the tunnel never carried traffic (handshake failed, cancelled...).
    pub failure: Option<String>,
}

/// True when the burst ends with at least [`TEARDOWN_RUN`] unanswered echoes.
pub fn torn_down(results: &[bool]) -> bool {
    results.len() >= TEARDOWN_RUN && results.iter().rev().take(TEARDOWN_RUN).all(|&hit| !hit)
}

/// Sets the WARP client id in the reserved bytes of the WireGuard u32 message
/// type. boringtun already emits `[type, 0, 0, 0, ...]`, so the three bytes are
/// overwritten in place; the packet keeps its length, which is what the server's
/// parser matches a handshake by.
pub fn add_reserved(packet: &[u8], reserved: [u8; 3]) -> Vec<u8> {
    let mut framed = packet.to_vec();
    if let Some(slot) = framed.get_mut(1..4) {
        slot.copy_from_slice(&reserved);
    }
    framed
}

/// Removes the WARP reserved header; None when the datagram is shorter than the
/// 4-byte header.
///
/// The reserved bytes are the upper three bytes of WireGuard's little-endian
/// u32 message type, not a prefix in front of the packet: stripping them would
/// shorten a fixed-size handshake reply below the length boringtun requires.
/// Zeroing restores the on-wire form the library parses.
pub fn strip_reserved(datagram: &[u8]) -> Option<Vec<u8>> {
    let mut wire = datagram.to_vec();
    wire.get_mut(1..4)?.fill(0);
    Some(wire)
}

/// RFC 1071 internet checksum: one's-complement sum of big-endian 16-bit words
/// with the carry folded back in, then complemented. An odd trailing byte is
/// padded with zero.
pub fn checksum(bytes: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    for pair in bytes.chunks(2) {
        let high = u16::from(pair[0]) << 8;
        let low = pair.get(1).map_or(0, |&byte| u16::from(byte));
        sum += u32::from(high | low);
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// Builds an IPv4 packet with a correct header checksum.
pub fn ipv4_packet(src: Ipv4Addr, dst: Ipv4Addr, protocol: u8, payload: &[u8]) -> Vec<u8> {
    let total_len = 20 + payload.len();
    let mut packet = Vec::with_capacity(total_len);
    packet.extend_from_slice(&[0x45, 0x00]);
    packet.extend_from_slice(&(total_len as u16).to_be_bytes());
    packet.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 64, protocol, 0x00, 0x00]);
    packet.extend_from_slice(&src.octets());
    packet.extend_from_slice(&dst.octets());
    let header_sum = checksum(&packet);
    packet[10..12].copy_from_slice(&header_sum.to_be_bytes());
    packet.extend_from_slice(payload);
    packet
}

/// TCP checksum: the IPv4 pseudo-header (src, dst, zero, protocol, TCP length)
/// followed by the segment itself.
pub fn tcp_checksum(segment: &[u8], src: Ipv4Addr, dst: Ipv4Addr) -> u16 {
    let mut sum = Vec::with_capacity(12 + segment.len());
    sum.extend_from_slice(&src.octets());
    sum.extend_from_slice(&dst.octets());
    sum.extend_from_slice(&[0x00, IPV4_PROTO_TCP]);
    sum.extend_from_slice(&(segment.len() as u16).to_be_bytes());
    sum.extend_from_slice(segment);
    checksum(&sum)
}

/// Builds an ICMP echo request to [`ECHO_TARGET`].
pub fn icmp_echo_request(id: u16, seq: u16) -> Vec<u8> {
    let mut message = Vec::with_capacity(8 + ECHO_PAYLOAD);
    message.extend_from_slice(&[ICMP_ECHO_REQUEST, 0x00, 0x00, 0x00]);
    message.extend_from_slice(&id.to_be_bytes());
    message.extend_from_slice(&seq.to_be_bytes());
    message.extend(std::iter::repeat_n(0x5a, ECHO_PAYLOAD));
    let sum = checksum(&message);
    message[2..4].copy_from_slice(&sum.to_be_bytes());
    ipv4_packet(INNER_SRC, ECHO_TARGET, IPV4_PROTO_ICMP, &message)
}

/// Parses an ICMP echo reply; Some((id, seq)) when the packet is a reply whose
/// IPv4 header checksum verifies.
pub fn parse_echo_reply(packet: &[u8]) -> Option<(u16, u16)> {
    let header_len = usize::from(packet.first()? & 0x0f) * 4;
    let header = packet.get(..header_len)?;
    if checksum(header) != 0 {
        return None;
    }
    let (_, protocol, payload) = parse_ipv4(packet)?;
    if protocol != IPV4_PROTO_ICMP || payload.len() < 8 {
        return None;
    }
    if payload[0] != ICMP_ECHO_REPLY || payload[1] != 0 || checksum(payload) != 0 {
        return None;
    }
    let id = u16::from_be_bytes([payload[4], payload[5]]);
    let seq = u16::from_be_bytes([payload[6], payload[7]]);
    Some((id, seq))
}

/// Splits an IPv4 packet into (source, protocol, payload after the header).
fn parse_ipv4(packet: &[u8]) -> Option<(Ipv4Addr, u8, &[u8])> {
    if packet.len() < 20 || packet[0] >> 4 != 4 {
        return None;
    }
    let header_len = usize::from(packet[0] & 0x0f) * 4;
    if header_len < 20 {
        return None;
    }
    let payload = packet.get(header_len..)?;
    let src = Ipv4Addr::new(packet[12], packet[13], packet[14], packet[15]);
    Some((src, packet[9], payload))
}

/// A parsed inbound TCP segment.
pub(crate) struct TcpSegment {
    pub(crate) flags: u8,
    seq: u32,
    pub(crate) payload: Vec<u8>,
}

/// Parses the TCP segment carried by an IPv4 packet.
fn parse_tcp(packet: &[u8]) -> Option<TcpSegment> {
    let (_, protocol, segment) = parse_ipv4(packet)?;
    if protocol != IPV4_PROTO_TCP || segment.len() < 20 {
        return None;
    }
    let u32_at = |at: usize| -> u32 {
        u32::from_be_bytes([
            segment[at],
            segment[at + 1],
            segment[at + 2],
            segment[at + 3],
        ])
    };
    let data_offset = usize::from(segment[12] >> 4) * 4;
    let payload = segment.get(data_offset..)?.to_vec();
    Some(TcpSegment {
        flags: segment[13],
        seq: u32_at(4),
        payload,
    })
}

/// Commands the socket-owning task accepts.
enum Command {
    /// Encapsulate and send an IP packet.
    Send(Vec<u8>),
    /// Deliver the next IP packet for `(protocol, local port)` here.
    Listen(u8, u16, oneshot::Sender<Vec<u8>>),
    /// Deliver the echo reply for `seq` here.
    ListenEcho(u16, oneshot::Sender<()>),
}

/// A userspace WARP tunnel: one task owns the UDP socket, the `Tunn` and the
/// IP demux; callers reach it through channels.
pub struct TunnelTransport {
    commands: mpsc::Sender<Command>,
    task: tokio::task::JoinHandle<()>,
}

impl TunnelTransport {
    /// Brings the tunnel up: spawns the socket task and completes a handshake
    /// through it. A handshake that gets no response is retried once before
    /// the tunnel is reported as failed.
    pub async fn open(
        identity: &Identity,
        endpoint: SocketAddr,
        handshake_timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Self, String> {
        let socket = UdpSocket::bind("0.0.0.0:0")
            .await
            .map_err(|e| format!("cannot bind a UDP socket: {e}"))?;
        socket
            .connect(endpoint)
            .await
            .map_err(|e| format!("cannot connect to {endpoint}: {e}"))?;

        let private_key =
            decode_key(&identity.private_key).ok_or("identity private key is not valid base64")?;
        let peer_public_key = decode_key(&identity.peer_public_key)
            .ok_or("identity peer public key is not valid base64")?;

        let (commands, receiver) = mpsc::channel(64);
        let (ready, handshake) = oneshot::channel();
        let task_cancel = cancel.clone();
        let reserved = identity.reserved;
        let task = tokio::spawn(async move {
            socket_loop(
                socket,
                receiver,
                private_key,
                peer_public_key,
                reserved,
                ready,
                handshake_timeout,
                task_cancel,
            )
            .await;
        });

        let transport = Self { commands, task };
        match handshake.await {
            Ok(Ok(())) => Ok(transport),
            Ok(Err(reason)) => Err(reason),
            // The loop died before reporting: the socket closed or a send failed.
            Err(_) => Err("handshake failed: tunnel task stopped".to_string()),
        }
    }

    /// Sends one echo and waits for its reply, returning the round-trip time.
    async fn ping(commands: &mpsc::Sender<Command>, seq: u16, wait: Duration) -> Option<Duration> {
        let (sender, receiver) = oneshot::channel();
        commands.send(Command::ListenEcho(seq, sender)).await.ok()?;
        let sent = Instant::now();
        commands
            .send(Command::Send(icmp_echo_request(ECHO_ID, seq)))
            .await
            .ok()?;
        match timeout(wait, receiver).await {
            Ok(Ok(())) => Some(sent.elapsed()),
            _ => None,
        }
    }

    /// Opens a TCP connection through the tunnel to `dst`.
    pub async fn tcp_connect(&self, dst: SocketAddr) -> Result<TunnelTcp, String> {
        let dst_v4: Ipv4Addr = match dst.ip() {
            std::net::IpAddr::V4(v4) => v4,
            std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().ok_or("the tunnel exit is not IPv4")?,
        };
        TunnelTcp::connect(self, dst_v4, dst.port()).await
    }
}

impl Drop for TunnelTransport {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn recv_ip(
    commands: &mpsc::Sender<Command>,
    protocol: u8,
    local_port: u16,
    wait: Duration,
) -> Result<Vec<u8>, String> {
    let (sender, receiver) = oneshot::channel();
    commands
        .send(Command::Listen(protocol, local_port, sender))
        .await
        .map_err(|_| "tunnel task stopped".to_string())?;
    timeout(wait, receiver)
        .await
        .map_err(|_| "timed out waiting for a packet".to_string())?
        .map_err(|_| "tunnel task stopped".to_string())
}

/// One task per tunnel: owns the socket and the `Tunn`, so every encapsulation
/// happens in one place and no handshake state is shared.
#[allow(clippy::too_many_arguments)]
async fn socket_loop(
    socket: UdpSocket,
    mut commands: mpsc::Receiver<Command>,
    private_key: [u8; 32],
    peer_public_key: [u8; 32],
    reserved: [u8; 3],
    ready: oneshot::Sender<Result<(), String>>,
    handshake_timeout: Duration,
    cancel: CancellationToken,
) {
    let mut tunn = Tunn::new(
        StaticSecret::from(private_key),
        PublicKey::from(peer_public_key),
        None,
        None,
        rand::random::<u8>() as u32,
        None,
    );
    let endpoint = match socket.peer_addr() {
        Ok(peer) => peer,
        Err(e) => {
            let _ = ready.send(Err(format!("tunnel socket is not connected: {e}")));
            return;
        }
    };
    let mut network_buffer = [0u8; 65_536];
    let mut tunnel_buffer = [0u8; 65_536];

    // Handshake before anything else flows: a tunnel that cannot handshake is a
    // failure, not an endpoint that merely answers nothing. A retry must force a
    // resend, because the first initiation is still "in progress" from boringtun's
    // point of view and a plain call would return Done without writing anything.
    let mut handshaken = false;
    for attempt in 0..2 {
        let initiation = match tunn.format_handshake_initiation(&mut network_buffer, attempt > 0) {
            TunnResult::WriteToNetwork(packet) => add_reserved(packet, reserved),
            TunnResult::Done => {
                let _ = ready.send(Err(
                    "handshake already in progress on a fresh tunnel".to_string()
                ));
                return;
            }
            TunnResult::Err(e) => {
                let _ = ready.send(Err(format!("cannot format a handshake initiation: {e:?}")));
                return;
            }
            TunnResult::WriteToTunnelV4(..) | TunnResult::WriteToTunnelV6(..) => {
                let _ = ready.send(Err("unexpected tunnel write while handshaking".to_string()));
                return;
            }
        };
        if socket.send(&initiation).await.is_err() {
            let _ = ready.send(Err("cannot send the handshake initiation".to_string()));
            return;
        }
        let response = tokio::select! {
            _ = cancel.cancelled() => None,
            received = timeout(handshake_timeout, socket.recv(&mut tunnel_buffer)) => {
                match received {
                    Ok(Ok(len)) => Some(tunnel_buffer[..len].to_vec()),
                    Ok(Err(e)) => {
                        let _ = ready.send(Err(format!("handshake receive failed: {e}")));
                        return;
                    }
                    // A timeout: fall through so the forced resend runs once.
                    Err(_) => None,
                }
            }
        };
        let Some(response) = response.and_then(|datagram| strip_reserved(&datagram)) else {
            continue;
        };
        match tunn.decapsulate(Some(endpoint.ip()), &response, &mut network_buffer) {
            // Only a type-2 response yields a network write: boringtun hands
            // back the session-establishing keepalive here. A cookie reply
            // returns `Done` and leaves no session, so `Done` is not a handshake.
            TunnResult::WriteToNetwork(keepalive) => {
                let framed = add_reserved(keepalive, reserved);
                if socket.send(&framed).await.is_err() {
                    let _ = ready.send(Err("cannot send the handshake keepalive".to_string()));
                    return;
                }
                handshaken = true;
                break;
            }
            TunnResult::Err(e) => {
                let _ = ready.send(Err(format!("handshake rejected: {e:?}")));
                return;
            }
            _ => {}
        }
    }
    if !handshaken {
        let _ = ready.send(Err("handshake failed: timeout".to_string()));
        return;
    }
    let _ = ready.send(Ok(()));

    let mut listeners: HashMap<(u8, u16), oneshot::Sender<Vec<u8>>> = HashMap::new();
    let mut echo_listeners: HashMap<u16, oneshot::Sender<()>> = HashMap::new();
    let mut keepalive = tokio::time::interval(KEEPALIVE_INTERVAL);
    keepalive.tick().await;

    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = keepalive.tick() => {
                if let TunnResult::WriteToNetwork(packet) = tunn.encapsulate(&[], &mut network_buffer) {
                    let framed = add_reserved(packet, reserved);
                    if socket.send(&framed).await.is_err() { break; }
                }
            }
            command = commands.recv() => match command {
                None => break,
                Some(Command::Send(packet)) => {
                    match tunn.encapsulate(&packet, &mut network_buffer) {
                        TunnResult::WriteToNetwork(datagram) => {
                            let framed = add_reserved(datagram, reserved);
                            if socket.send(&framed).await.is_err() { break; }
                        }
                        TunnResult::Err(_) => break,
                        _ => {}
                    }
                }
                Some(Command::Listen(protocol, port, sender)) => {
                    listeners.insert((protocol, port), sender);
                }
                Some(Command::ListenEcho(seq, sender)) => {
                    echo_listeners.insert(seq, sender);
                }
            },
            received = socket.recv(&mut tunnel_buffer) => {
                let len = match received {
                    Ok(len) => len,
                    Err(_) => break,
                };
                let Some(datagram) = strip_reserved(&tunnel_buffer[..len]) else {
                    continue;
                };
                match tunn.decapsulate(Some(endpoint.ip()), &datagram, &mut network_buffer) {
                    TunnResult::WriteToNetwork(out) => {
                        let framed = add_reserved(out, reserved);
                        if socket.send(&framed).await.is_err() { break; }
                        // decapsulate's contract: repeat with an empty datagram until Done.
                        while let TunnResult::WriteToNetwork(queued) =
                            tunn.decapsulate(None, &[], &mut network_buffer)
                        {
                            let framed = add_reserved(queued, reserved);
                            if socket.send(&framed).await.is_err() { break; }
                        }
                    }
                    TunnResult::WriteToTunnelV4(packet, _) => {
                        route_ipv4(packet, &mut listeners, &mut echo_listeners);
                    }
                    TunnResult::Done | TunnResult::WriteToTunnelV6(..) => {}
                    TunnResult::Err(_) => break,
                }
            }
        }
    }
}

/// Hands a decapsulated IPv4 packet to whoever is waiting for it. Echo replies
/// are matched by sequence number, so a late reply is never credited to a
/// later echo.
fn route_ipv4(
    packet: &[u8],
    listeners: &mut HashMap<(u8, u16), oneshot::Sender<Vec<u8>>>,
    echo_listeners: &mut HashMap<u16, oneshot::Sender<()>>,
) {
    let Some((_, protocol, payload)) = parse_ipv4(packet) else {
        return;
    };
    if protocol == IPV4_PROTO_ICMP {
        if let Some((id, seq)) = parse_echo_reply(packet)
            && id == ECHO_ID
            && let Some(sender) = echo_listeners.remove(&seq)
        {
            let _ = sender.send(());
        }
        return;
    }
    let local_port = (protocol == IPV4_PROTO_TCP)
        .then(|| payload.get(2..4))
        .flatten()
        .and_then(|bytes| bytes.try_into().ok())
        .map(u16::from_be_bytes);
    if let Some(port) = local_port
        && let Some(sender) = listeners.remove(&(protocol, port))
    {
        let _ = sender.send(packet.to_vec());
    }
}

/// A TCP connection through a [`TunnelTransport`]: just enough of TCP for one
/// small request/response exchange (three-way handshake, in-order data, FIN).
/// Out-of-order segments are dropped; a single HTTPS exchange rarely needs them.
pub struct TunnelTcp {
    commands: mpsc::Sender<Command>,
    dst: Ipv4Addr,
    dst_port: u16,
    src_port: u16,
    /// Sequence number of the next byte we send.
    next_seq: u32,
    /// Sequence number of the next byte we expect from the peer.
    ack_seq: u32,
    /// Segments that arrived ahead of `ack_seq`, keyed by their sequence number.
    out_of_order: BTreeMap<u32, TcpSegment>,
}

pub(crate) const TCP_FIN: u8 = 0x01;
pub(crate) const TCP_SYN: u8 = 0x02;
const TCP_RST: u8 = 0x04;
pub(crate) const TCP_PSH: u8 = 0x08;
pub(crate) const TCP_ACK: u8 = 0x10;

impl TunnelTcp {
    async fn connect(
        transport: &TunnelTransport,
        dst: Ipv4Addr,
        dst_port: u16,
    ) -> Result<Self, String> {
        let src_port: u16 = rand::random::<u16>() | 0x8000;
        let mut conn = Self {
            commands: transport.commands.clone(),
            dst,
            dst_port,
            src_port,
            next_seq: rand::random::<u32>(),
            ack_seq: 0,
            out_of_order: BTreeMap::new(),
        };
        conn.send(TCP_SYN, &[]).await?;
        // The SYN-ACK is read directly: `recv` only delivers segments that
        // continue the stream, and the peer's first sequence number is not
        // known until this reply.
        let reply = loop {
            let packet = recv_ip(&conn.commands, IPV4_PROTO_TCP, src_port, TCP_WAIT).await?;
            let segment = parse_tcp(&packet).ok_or("malformed TCP segment from the tunnel")?;
            if segment.flags & TCP_RST != 0 {
                return Err("connection refused by the tunnel exit".to_string());
            }
            if segment.flags & TCP_SYN != 0 && segment.flags & TCP_ACK != 0 {
                break segment;
            }
        };
        conn.ack_seq = reply.seq.wrapping_add(1);
        conn.send(TCP_ACK, &[]).await?;
        Ok(conn)
    }

    /// Sends one segment and advances our sequence number past its payload.
    async fn send(&mut self, flags: u8, payload: &[u8]) -> Result<(), String> {
        let mut segment = Vec::with_capacity(20 + payload.len());
        segment.extend_from_slice(&self.src_port.to_be_bytes());
        segment.extend_from_slice(&self.dst_port.to_be_bytes());
        segment.extend_from_slice(&self.next_seq.to_be_bytes());
        segment.extend_from_slice(&self.ack_seq.to_be_bytes());
        segment.push(0x50);
        segment.push(flags);
        // Receive window. The reorder buffer is unbounded, so a full window is
        // always honest; a small one would stall the sender once it filled.
        segment.extend_from_slice(&TCP_WINDOW.to_be_bytes());
        segment.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
        segment.extend_from_slice(payload);
        let sum = tcp_checksum(&segment, INNER_SRC, self.dst);
        segment[16..18].copy_from_slice(&sum.to_be_bytes());
        self.commands
            .send(Command::Send(ipv4_packet(
                INNER_SRC,
                self.dst,
                IPV4_PROTO_TCP,
                &segment,
            )))
            .await
            .map_err(|_| "tunnel task stopped".to_string())?;
        self.next_seq = self.next_seq.wrapping_add(payload.len() as u32);
        if flags & (TCP_SYN | TCP_FIN) != 0 {
            self.next_seq = self.next_seq.wrapping_add(1);
        }
        Ok(())
    }

    /// Waits for the next inbound segment that continues the byte stream.
    ///
    /// Segments the tunnel delivers early are held in `out_of_order` and released
    /// once the gap before them fills. Dropping them instead works, but every
    /// reordering then costs a retransmission round trip, and a TLS handshake
    /// over a lossy tunnel reorders constantly.
    pub(crate) async fn recv(&mut self) -> Result<TcpSegment, String> {
        loop {
            if let Some(segment) = self.take_in_order() {
                return Ok(segment);
            }
            let packet = recv_ip(&self.commands, IPV4_PROTO_TCP, self.src_port, TCP_WAIT).await?;
            let mut segment = parse_tcp(&packet).ok_or("malformed TCP segment from the tunnel")?;
            if segment.flags & TCP_RST != 0 {
                return Err("tunnel exit reset the connection".to_string());
            }
            // `ack_seq - seq` as a wrapping difference: small and positive means
            // the segment starts in the past, a huge value means it is ahead.
            let behind = self.ack_seq.wrapping_sub(segment.seq);
            if behind < u32::MAX / 2 {
                // Starts at or before `ack_seq`. Bytes already delivered are
                // trimmed off; a segment with nothing new is a pure duplicate.
                let behind = behind as usize;
                if segment.payload.len() <= behind {
                    self.send(TCP_ACK, &[]).await?;
                    continue;
                }
                segment.payload.drain(..behind);
                segment.flags &= !(TCP_SYN | TCP_FIN);
                segment.seq = self.ack_seq;
            }
            self.out_of_order.entry(segment.seq).or_insert(segment);
            self.send(TCP_ACK, &[]).await?;
        }
    }

    /// Pops the next in-order segment, if it has arrived, advancing `ack_seq`.
    fn take_in_order(&mut self) -> Option<TcpSegment> {
        let segment = self.out_of_order.remove(&self.ack_seq)?;
        let mut next = segment.seq.wrapping_add(segment.payload.len() as u32);
        if segment.flags & (TCP_SYN | TCP_FIN) != 0 {
            next = next.wrapping_add(1);
        }
        self.ack_seq = next;
        Some(segment)
    }

    /// Writes `bytes` as PSH-ACK segments, each within the MSS.
    pub(crate) async fn write_all(&mut self, bytes: &[u8]) -> Result<(), String> {
        for chunk in bytes.chunks(TCP_MSS) {
            self.send(TCP_PSH | TCP_ACK, chunk).await?;
        }
        Ok(())
    }
}

/// Brings up a tunnel to `endpoint` and measures it.
pub struct TunnelProbe {
    identity: Identity,
    endpoint: SocketAddr,
    handshake_timeout: Duration,
}

impl TunnelProbe {
    pub fn new(identity: &Identity, endpoint: SocketAddr, timeout: Duration) -> Self {
        Self {
            identity: identity.clone(),
            endpoint,
            handshake_timeout: timeout,
        }
    }

    /// Echo burst, then meta, under one overall cap: a tunnel that stalls
    /// anywhere reports a failure instead of holding its concurrency permit.
    /// Every failure lands in `failure` or a `None` field; this never errors.
    pub async fn measure(&self, cancel: &CancellationToken) -> TunnelReport {
        match timeout(MEASURE_CAP, self.measure_inner(cancel)).await {
            Ok(report) => report,
            Err(_) => TunnelReport {
                failure: Some("tier-2 measurement timed out".to_string()),
                ..Default::default()
            },
        }
    }

    async fn measure_inner(&self, cancel: &CancellationToken) -> TunnelReport {
        let mut report = TunnelReport::default();
        let transport = match TunnelTransport::open(
            &self.identity,
            self.endpoint,
            self.handshake_timeout,
            cancel,
        )
        .await
        {
            Ok(transport) => transport,
            Err(reason) => {
                report.failure = Some(reason);
                return report;
            }
        };

        // Fire the burst on a fixed cadence and collect replies afterwards: a
        // blocking wait per echo would make a lossy tunnel cost the full timeout
        // for every lost packet, and a torn-down tunnel loses every one. Each
        // ping is spawned the moment it is created: an unpolled future sends
        // nothing, so awaiting them only at the end fired the whole burst at once.
        let mut pending = Vec::with_capacity(usize::from(ECHO_BURST));
        for seq in 0..ECHO_BURST {
            if cancel.is_cancelled() {
                report.failure = Some("cancelled".to_string());
                return report;
            }
            let commands = transport.commands.clone();
            let ping_cancel = cancel.clone();
            pending.push(tokio::spawn(async move {
                tokio::select! {
                    _ = ping_cancel.cancelled() => None,
                    rtt = TunnelTransport::ping(&commands, seq, IO_WAIT) => rtt,
                }
            }));
            tokio::select! {
                _ = cancel.cancelled() => {
                    report.failure = Some("cancelled".to_string());
                    return report;
                }
                _ = tokio::time::sleep(ECHO_GAP) => {}
            }
        }
        let mut results = Vec::with_capacity(pending.len());
        let mut rtts: Vec<Duration> = Vec::new();
        for echo in pending {
            match echo.await.unwrap_or(None) {
                Some(rtt) => {
                    results.push(true);
                    rtts.push(rtt);
                }
                None => results.push(false),
            }
        }
        let lost = results.iter().filter(|&&hit| !hit).count();
        report.loss_pct = lost as f64 * 100.0 / results.len() as f64;
        report.torn_down = torn_down(&results);
        if !rtts.is_empty() {
            let total: Duration = rtts.iter().sum();
            report.tun_rtt_us = Some((total.as_micros() / rtts.len() as u128) as u32);
        }

        if !report.torn_down {
            match meta::fetch_meta(&transport).await {
                Ok(info) => report.meta = Some(info),
                Err(reason) => report.failure = Some(reason),
            }
        }
        report
    }
}

/// Tier 2 on the top ranked, unfiltered findings, at most `options.tunnel_concurrency`
/// tunnels at once. Never fails the scan: an unloadable identity leaves the
/// findings untouched.
pub async fn validate(
    findings: &mut [WarpFinding],
    options: &WarpOptions,
    cancel: &CancellationToken,
) {
    let identity = {
        #[cfg(feature = "mock")]
        {
            crate::identity::scripted_identity()
        }
        #[cfg(not(feature = "mock"))]
        {
            match crate::identity::load_identity() {
                Ok(identity) => identity,
                Err(_) => return,
            }
        }
    };

    let semaphore = Arc::new(Semaphore::new(options.tunnel_concurrency.max(1)));
    let handshake_timeout = Duration::from_millis(options.timeout_per_probe_ms);
    let mut probes = tokio::task::JoinSet::new();
    for finding in findings.iter().take(options.validate_count) {
        if finding.rank.is_none() || finding.filtered {
            continue;
        }
        let Ok(endpoint) = finding.endpoint.parse::<SocketAddr>() else {
            continue;
        };
        let Ok(permit) = semaphore.clone().acquire_owned().await else {
            break;
        };
        let probe = TunnelProbe::new(&identity, endpoint, handshake_timeout);
        let probe_cancel = cancel.clone();
        let name = finding.endpoint.clone();
        probes.spawn(async move {
            let report = tokio::select! {
                _ = probe_cancel.cancelled() => TunnelReport {
                    failure: Some("cancelled".to_string()),
                    ..Default::default()
                },
                report = probe.measure(&probe_cancel) => report,
            };
            drop(permit);
            (name, report)
        });
    }

    while let Some(joined) = probes.join_next().await {
        let Ok((endpoint, report)) = joined else {
            continue;
        };
        if let Some(finding) = findings
            .iter_mut()
            .find(|finding| finding.endpoint == endpoint)
        {
            apply_report(finding, &report);
        }
    }
}

/// Folds one measurement into its finding.
fn apply_report(finding: &mut WarpFinding, report: &TunnelReport) {
    if report.tun_rtt_us.is_some() {
        finding.tun_rtt_us = report.tun_rtt_us;
    }
    finding.loss_pct = Some(report.loss_pct);
    if let Some(info) = &report.meta {
        finding.colo = Some(info.colo.clone());
        finding.exit_country = Some(info.country.clone());
        finding.node_location = Some(info.node_location.clone());
    }
    if report.torn_down {
        finding.status = "torn-down";
        finding.rank = finding.rank.map(|rank| rank | TORN_DOWN_BIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_header_round_trip() {
        let reserved = [95, 253, 127];
        // boringtun emits a zero-reserved u32 type: [type, 0, 0, 0, ...]. The
        // client id overwrites the reserved bytes in place; the length is
        // unchanged, because the server matches a handshake by its fixed size.
        let wire = vec![1, 0, 0, 0, 0, 0, 0, 1];
        let framed = add_reserved(&wire, reserved);
        assert_eq!(framed, vec![1, 95, 253, 127, 0, 0, 0, 1]);
        assert_eq!(framed.len(), wire.len());
        assert_eq!(strip_reserved(&framed), Some(wire));
        assert_eq!(strip_reserved(&[4, 95, 253]), None);
        // A 92-byte reply stays 92 bytes.
        let mut reply = vec![2u8; 92];
        reply[1..4].copy_from_slice(&reserved);
        assert_eq!(strip_reserved(&reply).map(|p| p.len()), Some(92));
    }

    #[test]
    fn checksum_rfc1071_example() {
        let data = [0x00, 0x01, 0xf2, 0x03, 0xf4, 0xf5, 0xf6, 0xf7];
        assert_eq!(checksum(&data), 0x22_0d);
        assert_eq!(checksum(&[0xff, 0xff]), 0);
    }

    #[test]
    fn ipv4_header_checksum() {
        let packet = ipv4_packet(INNER_SRC, ECHO_TARGET, IPV4_PROTO_ICMP, &[0; 8]);
        assert_eq!(checksum(&packet[..20]), 0);
    }

    #[test]
    fn echo_request_parses_as_reply_shape() {
        let request = icmp_echo_request(0x1234, 7);
        let reply = {
            let mut reply = request.clone();
            reply[20] = ICMP_ECHO_REPLY;
            reply[22..24].copy_from_slice(&[0, 0]);
            let sum = checksum(&reply[20..]);
            reply[22..24].copy_from_slice(&sum.to_be_bytes());
            reply
        };
        assert_eq!(parse_echo_reply(&reply), Some((0x1234, 7)));
        assert_eq!(parse_echo_reply(&request), None);
    }

    #[test]
    fn torn_down_needs_a_silent_tail() {
        assert!(torn_down(&[true, true, false, false, false]));
        // Losses before a late answer are a flaky tunnel, not a kill.
        assert!(!torn_down(&[false, false, false, true]));
        assert!(!torn_down(&[true, true, true, false, false]));
        assert!(!torn_down(&[false, false]));
    }

    #[test]
    fn tcp_segment_round_trips_through_its_parser() {
        let payload = b"GET /meta HTTP/1.1\r\n";
        // A 20-byte TCP header with a declared data offset of 5 (20 bytes).
        let mut segment = Vec::new();
        segment.extend_from_slice(&40_000u16.to_be_bytes());
        segment.extend_from_slice(&443u16.to_be_bytes());
        segment.extend_from_slice(&7u32.to_be_bytes());
        segment.extend_from_slice(&9u32.to_be_bytes());
        segment.extend_from_slice(&[0x50, TCP_PSH | TCP_ACK]);
        segment.extend_from_slice(&(TCP_MSS as u16).to_be_bytes());
        segment.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
        assert_eq!(
            segment.len(),
            20,
            "the test header is a real 20-byte header"
        );
        segment.extend_from_slice(payload);
        let packet = ipv4_packet(
            INNER_SRC,
            Ipv4Addr::new(104, 16, 124, 96),
            IPV4_PROTO_TCP,
            &segment,
        );

        let parsed = parse_tcp(&packet).expect("segment parses");
        assert_eq!(parsed.seq, 7);
        assert_eq!(parsed.flags, TCP_PSH | TCP_ACK);
        assert_eq!(parsed.payload, payload);
    }

    /// The full tier-2 pass against Cloudflare. The endpoint flaps, so a
    /// handshake timeout is a network result rather than a test failure; the
    /// assertion is that a tunnel which comes up carries a echo reply and
    /// reads its exit from the trace endpoint.
    #[tokio::test]
    #[ignore = "live: brings up a real tunnel to Cloudflare; needs a registered identity"]
    async fn live_tier2_against_engage_endpoint() {
        let identity = crate::identity::load_identity().expect("a registered identity on disk");
        let endpoint: SocketAddr = "162.159.192.1:2408".parse().expect("endpoint");
        let probe = TunnelProbe::new(&identity, endpoint, Duration::from_secs(3));
        let report = probe.measure(&CancellationToken::new()).await;
        eprintln!("{report:#?}");
        // The handshake alone is not the claim: a live endpoint must answer at
        // least one echo, or the data plane (reserved framing, ICMP, demux) is broken.
        assert!(
            report.tun_rtt_us.is_some(),
            "no echo answered through the tunnel: {report:#?}"
        );
    }

    /// A real responder on localhost: a type-2 response exists only when
    /// boringtun produces one, and the responder's session is only established
    /// once the client's confirming keepalive arrives.
    #[tokio::test]
    async fn handshake_sends_the_confirming_keepalive() {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;
        use rand_core_06::OsRng;

        let client = StaticSecret::random_from_rng(OsRng);
        let server = StaticSecret::random_from_rng(OsRng);
        let client_public = PublicKey::from(&client);
        let server_public = PublicKey::from(&server);
        let responder = UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind responder");
        let endpoint: SocketAddr = responder.local_addr().expect("responder address");

        let responder_task = tokio::spawn(async move {
            let mut tunn = Tunn::new(server, client_public, None, None, 7, None);
            let mut datagram = [0u8; 65_536];
            let mut plain = [0u8; 65_536];
            let (len, peer) = timeout(Duration::from_secs(5), responder.recv_from(&mut datagram))
                .await
                .expect("no initiation arrived")
                .expect("responder recv");
            responder.connect(peer).await.expect("connect back");
            let wire = strip_reserved(&datagram[..len]).expect("framed initiation");
            let TunnResult::WriteToNetwork(response) = tunn.decapsulate(None, &wire, &mut plain)
            else {
                panic!("responder did not answer the initiation");
            };
            responder
                .send(&add_reserved(response, [0, 0, 0]))
                .await
                .expect("send response");

            let len = timeout(Duration::from_secs(5), responder.recv(&mut datagram))
                .await
                .expect("no keepalive arrived: the client never confirmed the session")
                .expect("responder recv");
            let keepalive = strip_reserved(&datagram[..len]).expect("framed keepalive");
            assert_eq!(keepalive[0], 4, "a transport-data packet, not a handshake");
            match tunn.decapsulate(None, &keepalive, &mut plain) {
                TunnResult::Done => {}
                other => panic!("the keepalive must decrypt: {other:?}"),
            }
        });

        let identity = Identity {
            private_key: STANDARD.encode(client.to_bytes()),
            peer_public_key: STANDARD.encode(server_public.as_bytes()),
            endpoint: endpoint.to_string(),
            reserved: [0, 0, 0],
        };
        let transport = TunnelTransport::open(
            &identity,
            endpoint,
            Duration::from_secs(5),
            &CancellationToken::new(),
        )
        .await
        .expect("the handshake must complete");
        responder_task.await.expect("responder task");
        drop(transport);
    }

    /// The echo burst must spread over `ECHO_GAP` per echo: a burst that leaves
    /// all at once is a different traffic shape from the one the DPI-kill
    /// signature (a silent tail) was defined against.
    #[tokio::test]
    async fn echo_burst_is_spaced_by_the_gap() {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;
        use rand_core_06::OsRng;

        let client = StaticSecret::random_from_rng(OsRng);
        let server = StaticSecret::random_from_rng(OsRng);
        let client_public = PublicKey::from(&client);
        let server_public = PublicKey::from(&server);
        let responder = UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind responder");
        let endpoint: SocketAddr = responder.local_addr().expect("responder address");

        let responder_task = tokio::spawn(async move {
            let mut first = [0u8; 65_536];
            let (len, peer) = responder.recv_from(&mut first).await.expect("initiation");
            responder.connect(peer).await.expect("connect back");
            let mut tunn = Tunn::new(server, client_public, None, None, 7, None);
            let mut plain = [0u8; 65_536];
            let mut arrivals: Vec<Duration> = Vec::new();
            let started = Instant::now();
            let mut datagram = first[..len].to_vec();
            loop {
                let wire = strip_reserved(&datagram).expect("framed datagram");
                match tunn.decapsulate(None, &wire, &mut plain) {
                    TunnResult::WriteToNetwork(response) => {
                        responder
                            .send(&add_reserved(response, [0, 0, 0]))
                            .await
                            .expect("send response");
                    }
                    TunnResult::WriteToTunnelV4(echo, _) => {
                        let (_, seq) = parse_echo_request_seq(echo).expect("an echo request");
                        let TunnResult::WriteToNetwork(framed) =
                            tunn.encapsulate(&echo_reply(seq), &mut plain)
                        else {
                            panic!("the echo reply must encapsulate");
                        };
                        responder
                            .send(&add_reserved(framed, [0, 0, 0]))
                            .await
                            .expect("send echo reply");
                        arrivals.push(started.elapsed());
                        if arrivals.len() == usize::from(ECHO_BURST) {
                            return arrivals;
                        }
                    }
                    TunnResult::Done => {}
                    other => panic!("unexpected decapsulate result: {other:?}"),
                }
                datagram = vec![0u8; 65_536];
                let len = timeout(Duration::from_secs(5), responder.recv(&mut datagram))
                    .await
                    .expect("the burst stalled")
                    .expect("responder recv");
                datagram.truncate(len);
            }
        });

        let identity = Identity {
            private_key: STANDARD.encode(client.to_bytes()),
            peer_public_key: STANDARD.encode(server_public.as_bytes()),
            endpoint: endpoint.to_string(),
            reserved: [0, 0, 0],
        };
        let probe = TunnelProbe::new(&identity, endpoint, Duration::from_secs(5));
        let report = probe.measure_inner(&CancellationToken::new()).await;

        let arrivals = responder_task.await.expect("responder task");
        let spread = *arrivals.last().expect("arrivals") - *arrivals.first().expect("arrivals");
        let floor = ECHO_GAP * u32::from(ECHO_BURST - 1) - ECHO_GAP / 2;
        assert!(
            spread >= floor,
            "the burst left within {spread:?}, expected at least {floor:?}; report: {report:#?}"
        );
        assert_eq!(
            report.loss_pct, 0.0,
            "every answered echo counts: {report:#?}"
        );
    }

    /// The sequence number of an ICMP echo request carried by `packet`.
    fn parse_echo_request_seq(packet: &[u8]) -> Option<(u16, u16)> {
        let (_, protocol, payload) = parse_ipv4(packet)?;
        (protocol == IPV4_PROTO_ICMP && payload[0] == ICMP_ECHO_REQUEST).then(|| {
            (
                u16::from_be_bytes([payload[4], payload[5]]),
                u16::from_be_bytes([payload[6], payload[7]]),
            )
        })
    }

    #[tokio::test]
    async fn inbound_routes_by_local_port_and_protocol() {
        let mut listeners = HashMap::new();
        let (sender, receiver) = oneshot::channel();
        listeners.insert((IPV4_PROTO_TCP, 40_000u16), sender);

        let mut segment = Vec::new();
        segment.extend_from_slice(&443u16.to_be_bytes());
        segment.extend_from_slice(&40_000u16.to_be_bytes());
        segment.resize(20, 0);
        let packet = ipv4_packet(
            Ipv4Addr::new(104, 16, 124, 96),
            INNER_SRC,
            IPV4_PROTO_TCP,
            &segment,
        );
        let mut echo_listeners = HashMap::new();
        route_ipv4(&packet, &mut listeners, &mut echo_listeners);

        assert_eq!(
            receiver.await,
            Ok(packet),
            "the listener for port 40,000 got the packet"
        );
    }

    fn echo_reply(seq: u16) -> Vec<u8> {
        let mut message = Vec::with_capacity(8 + ECHO_PAYLOAD);
        message.extend_from_slice(&[ICMP_ECHO_REPLY, 0x00, 0x00, 0x00]);
        message.extend_from_slice(&ECHO_ID.to_be_bytes());
        message.extend_from_slice(&seq.to_be_bytes());
        message.extend(std::iter::repeat_n(0x5a, ECHO_PAYLOAD));
        let sum = checksum(&message);
        message[2..4].copy_from_slice(&sum.to_be_bytes());
        ipv4_packet(ECHO_TARGET, INNER_SRC, IPV4_PROTO_ICMP, &message)
    }

    #[tokio::test]
    async fn echo_reply_is_matched_by_sequence_number() {
        // Waiting on echo 4 while echo 3's late reply arrives: the late reply
        // must be dropped, not credited to 4.
        let mut listeners = HashMap::new();
        let mut echo_listeners: HashMap<u16, oneshot::Sender<()>> = HashMap::new();
        let (sender, receiver) = oneshot::channel();
        echo_listeners.insert(4, sender);

        route_ipv4(&echo_reply(3), &mut listeners, &mut echo_listeners);
        assert!(
            !matches!(
                tokio::time::timeout(Duration::from_millis(50), receiver).await,
                Ok(Ok(()))
            ),
            "a reply for another sequence number must not wake this echo"
        );

        let (sender, receiver) = oneshot::channel();
        echo_listeners.insert(4, sender);
        route_ipv4(&echo_reply(4), &mut listeners, &mut echo_listeners);
        assert!(receiver.await.is_ok(), "the matching reply wakes its echo");
    }
}
