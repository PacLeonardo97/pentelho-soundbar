use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use rand::Rng;
use sha1::{Digest, Sha1};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};

use crate::domain::voice::ports::RawTeamspeakVoicePacket;
use crate::infrastructure::teamspeak::client::{TsChannel, TsUser};
use crate::infrastructure::teamspeak::escape::{escape_ts, parse_query_rows};
use crate::infrastructure::teamspeak::protocol::crypt::{INIT1_PACKET_TYPE, TsCrypt};
use crate::infrastructure::teamspeak::protocol::identity::TsIdentity;
use crate::infrastructure::teamspeak::protocol::license::generate_temporary_key;
use crate::infrastructure::teamspeak::protocol::quicklz;
use crate::infrastructure::teamspeak::stream_signaling::{
    StreamNotification, parse_stream_notification,
};
use crate::shared::error::{AppError, AppResult};

const INIT_VERSION: u32 = 1_566_914_096; // 3.5.0 [Stable]
const PT_VOICE: u8 = 0;
const PT_VOICE_WHISPER: u8 = 1;
const PT_COMMAND: u8 = 2;
const PT_COMMAND_LOW: u8 = 3;
const PT_PING: u8 = 4;
const PT_PONG: u8 = 5;
const PT_ACK: u8 = 6;
const PT_ACK_LOW: u8 = 7;

const FLAG_FRAGMENTED: u8 = 0x10;
const FLAG_NEW_PROTOCOL: u8 = 0x20;
const FLAG_COMPRESSED: u8 = 0x40;
const FLAG_UNENCRYPTED: u8 = 0x80;

const CLIENT_VERSION: &str = "3.?.? [Build: 5680278000]";
const CLIENT_PLATFORM: &str = "Windows";
const CLIENT_VERSION_SIGN: &str =
    "DX5NIYLvfJEUjuIbCidnoeozxIDRRkpq3I9vVMBmE9L2qnekOoBzSenkzsg2lC9CMv8K5hkEzhr2TYUYSwUXCg==";

#[derive(Debug, Clone)]
pub struct TsConnectOptions {
    pub address: SocketAddr,
    pub nickname: String,
    pub server_password: String,
    pub default_channel: String,
    pub default_channel_password: String,
}

#[derive(Debug, Clone, Default)]
pub struct LiveDirectory {
    pub channels: BTreeMap<String, TsChannel>,
    pub users: BTreeMap<u64, TsUser>,
    pub client_id: u16,
    pub channel_id: Option<String>,
    pub own_uid: Option<String>,
    pub server_version: Option<String>,
    pub server_extensions: Vec<String>,
    pub remote_host: String,
}

#[derive(Debug, Clone)]
pub enum TsLiveEvent {
    DirectoryUpdated(Vec<TsChannel>),
    TextMessage {
        invoker_id: u64,
        invoker_uid: String,
        invoker_name: String,
        message: String,
        target_mode: u8,
    },
    StreamNotification(StreamNotification),
    Disconnected,
}

type CommandRowsReply = oneshot::Sender<AppResult<Vec<HashMap<String, String>>>>;

enum OutgoingCmd {
    Exec(String),
    ExecWithResponse {
        cmd: String,
        reply: CommandRowsReply,
    },
    InitFileUpload {
        cmd: String,
        reply: oneshot::Sender<AppResult<HashMap<String, String>>>,
    },
    Voice {
        frame: Vec<u8>,
        codec: u8,
    },
    Disconnect,
}

#[derive(Clone)]
pub struct TsConnectionHandle {
    tx: mpsc::Sender<OutgoingCmd>,
    directory: Arc<RwLock<LiveDirectory>>,
}

impl TsConnectionHandle {
    pub async fn exec_command(&self, cmd: String) -> AppResult<()> {
        self.tx
            .send(OutgoingCmd::Exec(cmd))
            .await
            .map_err(|_| AppError::conflict("Conexão TeamSpeak encerrada"))
    }

    pub async fn exec_command_rows(&self, cmd: String) -> AppResult<Vec<HashMap<String, String>>> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(OutgoingCmd::ExecWithResponse { cmd, reply: tx })
            .await
            .map_err(|_| AppError::conflict("Conexão TeamSpeak encerrada"))?;
        tokio::time::timeout(Duration::from_secs(6), rx)
            .await
            .map_err(|_| AppError::service_unavailable("Timeout aguardando resposta do TeamSpeak"))?
            .map_err(|_| AppError::conflict("Conexão TeamSpeak encerrada"))?
    }

    pub async fn init_file_upload(&self, cmd: String) -> AppResult<HashMap<String, String>> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(OutgoingCmd::InitFileUpload { cmd, reply: tx })
            .await
            .map_err(|_| AppError::conflict("Conexão TeamSpeak encerrada"))?;
        tokio::time::timeout(Duration::from_secs(6), rx)
            .await
            .map_err(|_| {
                AppError::service_unavailable("Timeout aguardando ftinitupload do TeamSpeak")
            })?
            .map_err(|_| AppError::conflict("Conexão TeamSpeak encerrada"))?
    }

    pub fn server_info(&self) -> (String, Option<String>, Vec<String>) {
        let guard = self
            .directory
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            guard.remote_host.clone(),
            guard.server_version.clone(),
            guard.server_extensions.clone(),
        )
    }

    pub async fn send_voice(&self, frame: Vec<u8>, codec: u8) -> AppResult<()> {
        self.tx
            .send(OutgoingCmd::Voice { frame, codec })
            .await
            .map_err(|_| AppError::conflict("Conexão TeamSpeak encerrada"))
    }

    pub async fn disconnect(&self) {
        let _ = self.tx.send(OutgoingCmd::Disconnect).await;
    }

    pub fn snapshot(&self) -> (Vec<TsChannel>, Vec<TsUser>, u16, Option<String>) {
        let guard = self
            .directory
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let channels = guard.channels.values().cloned().collect();
        let users = guard
            .users
            .values()
            .filter(|u| u.id != u64::from(guard.client_id))
            .cloned()
            .collect();
        (channels, users, guard.client_id, guard.channel_id.clone())
    }

    pub fn own_uid(&self) -> Option<String> {
        self.directory
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .own_uid
            .clone()
    }
}

struct PendingResend {
    raw_datagram: Vec<u8>,
    last_sent: Instant,
}

struct SessionState {
    socket: UdpSocket,
    crypt: TsCrypt,
    opts: TsConnectOptions,
    directory: Arc<RwLock<LiveDirectory>>,
    client_id: u16,
    next_id: [u16; 9],
    send_gen: [u32; 9],
    recv_next_cmd: u16,
    recv_gen_cmd: u32,
    recv_next_low: u16,
    recv_gen_low: u32,
    recv_gen_voice: u32,
    last_voice_packet_id: Option<u16>,
    voice_dropped_packets: u64,
    cmd_queue: HashMap<u16, (u8, Vec<u8>)>,
    low_queue: HashMap<u16, (u8, Vec<u8>)>,
    cmd_frag: Vec<u8>,
    cmd_frag_compressed: bool,
    low_frag: Vec<u8>,
    low_frag_compressed: bool,
    pending_acks: HashMap<(u8, u16), PendingResend>,
    last_init_datagram: Option<Vec<u8>>,
    answered_init3: Option<Vec<u8>>,
    init_done: bool,
    connected_tx: Option<oneshot::Sender<AppResult<u16>>>,
    events_tx: Option<mpsc::UnboundedSender<TsLiveEvent>>,
    voice_tx: Option<mpsc::Sender<RawTeamspeakVoicePacket>>,
    pending_response: Option<(Vec<HashMap<String, String>>, CommandRowsReply)>,
    pending_ft_upload: Option<oneshot::Sender<AppResult<HashMap<String, String>>>>,
}

/// Opens a live UDP connection to a `TeamSpeak` 3 / 6 server, completes the full
/// cryptographic handshake (`Init1` + `initivexpand2`/`clientinitiv` + `clientinit` + `initserver`),
/// and spawns the background keepalive/command/directory task.
pub async fn connect_teamspeak(
    identity: TsIdentity,
    opts: TsConnectOptions,
) -> AppResult<(TsConnectionHandle, u16)> {
    connect_teamspeak_with_events_and_voice(identity, opts, None, None).await
}

pub async fn connect_teamspeak_with_events(
    identity: TsIdentity,
    opts: TsConnectOptions,
    events_tx: Option<mpsc::UnboundedSender<TsLiveEvent>>,
) -> AppResult<(TsConnectionHandle, u16)> {
    connect_teamspeak_with_events_and_voice(identity, opts, events_tx, None).await
}

pub async fn connect_teamspeak_with_events_and_voice(
    identity: TsIdentity,
    opts: TsConnectOptions,
    events_tx: Option<mpsc::UnboundedSender<TsLiveEvent>>,
    voice_tx: Option<mpsc::Sender<RawTeamspeakVoicePacket>>,
) -> AppResult<(TsConnectionHandle, u16)> {
    let bind_addr: SocketAddr = if opts.address.is_ipv6() {
        "[::]:0".parse().expect("ipv6 bind")
    } else {
        "0.0.0.0:0".parse().expect("ipv4 bind")
    };
    let socket = UdpSocket::bind(bind_addr).await?;
    socket.connect(opts.address).await?;

    let derived_ts3_uid = base64::engine::general_purpose::STANDARD
        .encode(Sha1::digest(identity.public_key_base64().as_bytes()));
    let directory = Arc::new(RwLock::new(LiveDirectory {
        remote_host: opts.address.ip().to_string(),
        own_uid: Some(derived_ts3_uid),
        ..Default::default()
    }));
    let (cmd_tx, cmd_rx) = mpsc::channel(128);
    let (connected_tx, connected_rx) = oneshot::channel();

    let mut next_id = [0u16; 9];
    next_id[usize::from(PT_COMMAND)] = 1;
    next_id[usize::from(INIT1_PACKET_TYPE)] = 101;

    let mut state = SessionState {
        socket,
        crypt: TsCrypt::new(identity),
        opts,
        directory: Arc::clone(&directory),
        client_id: 0,
        next_id,
        send_gen: [0; 9],
        recv_next_cmd: 0,
        recv_gen_cmd: 0,
        recv_next_low: 0,
        recv_gen_low: 0,
        recv_gen_voice: 0,
        last_voice_packet_id: None,
        voice_dropped_packets: 0,
        cmd_queue: HashMap::new(),
        low_queue: HashMap::new(),
        cmd_frag: Vec::new(),
        cmd_frag_compressed: false,
        low_frag: Vec::new(),
        low_frag_compressed: false,
        pending_acks: HashMap::new(),
        last_init_datagram: None,
        answered_init3: None,
        init_done: false,
        connected_tx: Some(connected_tx),
        events_tx,
        voice_tx,
        pending_response: None,
        pending_ft_upload: None,
    };

    // Send Init1 Step 0 immediately.
    let init0 = build_init1_start();
    state.send_init1(&init0).await?;

    tokio::spawn(async move {
        run_session_loop(state, cmd_rx).await;
    });

    let clid = tokio::time::timeout(Duration::from_secs(20), connected_rx)
        .await
        .map_err(|_| AppError::service_unavailable("Timeout de conexão TeamSpeak (20s)"))?
        .map_err(|_| {
            AppError::service_unavailable("Conexão TeamSpeak encerrada durante handshake")
        })??;

    let handle = TsConnectionHandle {
        tx: cmd_tx,
        directory,
    };
    let _ = handle.exec_command("channelsubscribeall".to_owned()).await;
    Ok((handle, clid))
}

async fn run_session_loop(mut state: SessionState, mut cmd_rx: mpsc::Receiver<OutgoingCmd>) {
    let mut buf = vec![0u8; 4096];
    let mut ping_tick = tokio::time::interval(Duration::from_secs(5));
    let mut resend_tick = tokio::time::interval(Duration::from_millis(500));

    loop {
        tokio::select! {
            recv = state.socket.recv(&mut buf) => {
                match recv {
                    Ok(n) if n >= 11 => {
                        if let Err(err) = state.handle_datagram(&buf[..n]).await {
                            tracing::warn!(error = %err, "teamspeak datagram handling error");
                        }
                    }
                    Ok(_) => {}
                    Err(err) => {
                        tracing::error!(error = %err, "teamspeak udp recv failed");
                        state.fail_handshake(AppError::service_unavailable(format!("Erro UDP TeamSpeak: {err}")));
                        break;
                    }
                }
            }
            Some(cmd) = cmd_rx.recv() => {
                match cmd {
                    OutgoingCmd::Exec(text) => {
                        if let Err(err) = state.send_command(PT_COMMAND, text.as_bytes(), false).await {
                            tracing::warn!(error = %err, "failed sending teamspeak command");
                        }
                    }
                    OutgoingCmd::ExecWithResponse { cmd, reply } => {
                        state.pending_response = Some((Vec::new(), reply));
                        if let Err(err) = state.send_command(PT_COMMAND, cmd.as_bytes(), false).await
                            && let Some((_, tx)) = state.pending_response.take()
                        {
                            let _ = tx.send(Err(err));
                        }
                    }
                    OutgoingCmd::InitFileUpload { cmd, reply } => {
                        state.pending_ft_upload = Some(reply);
                        if let Err(err) = state.send_command(PT_COMMAND, cmd.as_bytes(), false).await
                            && let Some(tx) = state.pending_ft_upload.take()
                        {
                            let _ = tx.send(Err(err));
                        }
                    }
                    OutgoingCmd::Voice { frame, codec } => {
                        let _ = state.send_voice_frame(&frame, codec).await;
                    }
                    OutgoingCmd::Disconnect => {
                        let _ = state.send_command(PT_COMMAND, b"clientdisconnect reasonid=8", false).await;
                        break;
                    }
                }
            }
            _ = ping_tick.tick() => {
                if state.crypt.crypto_init_complete() {
                    let _ = state.send_ping().await;
                }
            }
            _ = resend_tick.tick() => {
                let now = Instant::now();
                if !state.init_done
                    && let Some(ref dgram) = state.last_init_datagram
                {
                    let _ = state.socket.send(dgram).await;
                }
                for pending in state.pending_acks.values_mut() {
                    if now.duration_since(pending.last_sent) >= Duration::from_millis(500) {
                        let _ = state.socket.send(&pending.raw_datagram).await;
                        pending.last_sent = now;
                    }
                }
            }
        }
    }
    if let Some(ref tx) = state.events_tx {
        let _ = tx.send(TsLiveEvent::Disconnected);
    }
}

impl SessionState {
    fn fail_handshake(&mut self, err: AppError) {
        if let Some(tx) = self.connected_tx.take() {
            let _ = tx.send(Err(err));
        }
    }

    async fn send_init1(&mut self, payload: &[u8]) -> AppResult<()> {
        let mut header = [0u8; 5];
        header[0..2].copy_from_slice(&101u16.to_be_bytes());
        header[2..4].copy_from_slice(&0u16.to_be_bytes());
        header[4] = INIT1_PACKET_TYPE;

        let (ct, mac) =
            self.crypt
                .encrypt(INIT1_PACKET_TYPE, 101, 0, &header, payload, false, true)?;
        let mut dgram = Vec::with_capacity(8 + 5 + ct.len());
        dgram.extend_from_slice(&mac);
        dgram.extend_from_slice(&header);
        dgram.extend_from_slice(&ct);
        self.last_init_datagram = Some(dgram.clone());
        self.socket.send(&dgram).await?;
        Ok(())
    }

    async fn send_command(&mut self, pt: u8, payload: &[u8], dummy: bool) -> AppResult<()> {
        const MAX_CHUNK: usize = 487;
        let mut pos = 0usize;
        let mut first = true;

        while pos < payload.len() || (payload.is_empty() && first) {
            let end = (pos + MAX_CHUNK).min(payload.len());
            let last = end == payload.len();
            let flags = if first == last { 0 } else { FLAG_FRAGMENTED };
            let chunk = &payload[pos..end];

            let idx = usize::from(pt);
            let id = self.next_id[idx];
            let generation = self.send_gen[idx];
            self.next_id[idx] = id.wrapping_add(1);
            if self.next_id[idx] == 0 {
                self.send_gen[idx] = self.send_gen[idx].wrapping_add(1);
            }

            let mut header = [0u8; 5];
            header[0..2].copy_from_slice(&id.to_be_bytes());
            header[2..4].copy_from_slice(&self.client_id.to_be_bytes());
            header[4] = pt | flags | FLAG_NEW_PROTOCOL;

            let (ct, mac) = self
                .crypt
                .encrypt(pt, id, generation, &header, chunk, dummy, false)?;
            tracing::debug!(
                pt,
                id,
                flags = format_args!("{:#04x}", header[4]),
                dummy,
                chunk_len = chunk.len(),
                preview = %String::from_utf8_lossy(&chunk[..chunk.len().min(40)]),
                "ts send command"
            );
            let mut dgram = Vec::with_capacity(8 + 5 + ct.len());
            dgram.extend_from_slice(&mac);
            dgram.extend_from_slice(&header);
            dgram.extend_from_slice(&ct);
            self.socket.send(&dgram).await?;
            self.pending_acks.insert(
                (pt, id),
                PendingResend {
                    raw_datagram: dgram,
                    last_sent: Instant::now(),
                },
            );

            pos = end;
            first = false;
        }
        Ok(())
    }

    async fn send_ack(&mut self, ack_type: u8, packet_id: u16) -> AppResult<()> {
        let idx = usize::from(ack_type);
        let id = self.next_id[idx];
        let generation = self.send_gen[idx];
        self.next_id[idx] = id.wrapping_add(1);
        if self.next_id[idx] == 0 {
            self.send_gen[idx] = self.send_gen[idx].wrapping_add(1);
        }

        let payload = packet_id.to_be_bytes();
        let unencrypted = self.crypt.crypto_init_complete();
        let dummy = !unencrypted;
        let type_flagged = if unencrypted {
            ack_type | FLAG_UNENCRYPTED
        } else {
            ack_type
        };

        let mut header = [0u8; 5];
        header[0..2].copy_from_slice(&id.to_be_bytes());
        header[2..4].copy_from_slice(&self.client_id.to_be_bytes());
        header[4] = type_flagged;

        let (ct, mac) = self.crypt.encrypt(
            ack_type,
            id,
            generation,
            &header,
            &payload,
            dummy,
            unencrypted,
        )?;
        let mut dgram = Vec::with_capacity(8 + 5 + ct.len());
        dgram.extend_from_slice(&mac);
        dgram.extend_from_slice(&header);
        dgram.extend_from_slice(&ct);
        self.socket.send(&dgram).await?;
        Ok(())
    }

    async fn send_ping(&mut self) -> AppResult<()> {
        let idx = usize::from(PT_PING);
        let id = self.next_id[idx];
        let generation = self.send_gen[idx];
        self.next_id[idx] = id.wrapping_add(1);
        if self.next_id[idx] == 0 {
            self.send_gen[idx] = self.send_gen[idx].wrapping_add(1);
        }
        let mut header = [0u8; 5];
        header[0..2].copy_from_slice(&id.to_be_bytes());
        header[2..4].copy_from_slice(&self.client_id.to_be_bytes());
        header[4] = PT_PING | FLAG_UNENCRYPTED;
        let (ct, mac) = self
            .crypt
            .encrypt(PT_PING, id, generation, &header, &[], false, true)?;
        let mut dgram = Vec::with_capacity(8 + 5 + ct.len());
        dgram.extend_from_slice(&mac);
        dgram.extend_from_slice(&header);
        dgram.extend_from_slice(&ct);
        self.socket.send(&dgram).await?;
        Ok(())
    }

    async fn send_pong(&mut self, ping_id: u16) -> AppResult<()> {
        let idx = usize::from(PT_PONG);
        let id = self.next_id[idx];
        let generation = self.send_gen[idx];
        self.next_id[idx] = id.wrapping_add(1);
        let payload = ping_id.to_be_bytes();
        let mut header = [0u8; 5];
        header[0..2].copy_from_slice(&id.to_be_bytes());
        header[2..4].copy_from_slice(&self.client_id.to_be_bytes());
        header[4] = PT_PONG | FLAG_UNENCRYPTED;
        let (ct, mac) = self
            .crypt
            .encrypt(PT_PONG, id, generation, &header, &payload, false, true)?;
        let mut dgram = Vec::with_capacity(8 + 5 + ct.len());
        dgram.extend_from_slice(&mac);
        dgram.extend_from_slice(&header);
        dgram.extend_from_slice(&ct);
        self.socket.send(&dgram).await?;
        Ok(())
    }

    async fn send_voice_frame(&mut self, frame: &[u8], codec: u8) -> AppResult<()> {
        let idx = usize::from(PT_VOICE);
        let id = self.next_id[idx];
        let generation = self.send_gen[idx];
        self.next_id[idx] = id.wrapping_add(1);
        if self.next_id[idx] == 0 {
            self.send_gen[idx] = self.send_gen[idx].wrapping_add(1);
        }
        let mut payload = Vec::with_capacity(3 + frame.len());
        payload.extend_from_slice(&id.to_be_bytes());
        payload.push(codec);
        payload.extend_from_slice(frame);

        let mut header = [0u8; 5];
        header[0..2].copy_from_slice(&id.to_be_bytes());
        header[2..4].copy_from_slice(&self.client_id.to_be_bytes());
        header[4] = PT_VOICE | FLAG_UNENCRYPTED;
        let (ct, mac) = self
            .crypt
            .encrypt(PT_VOICE, id, generation, &header, &payload, false, true)?;
        let mut dgram = Vec::with_capacity(8 + 5 + ct.len());
        dgram.extend_from_slice(&mac);
        dgram.extend_from_slice(&header);
        dgram.extend_from_slice(&ct);
        self.socket.send(&dgram).await?;
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    async fn handle_datagram(&mut self, raw: &[u8]) -> AppResult<()> {
        let mac = &raw[..8];
        let header = &raw[8..11];
        let packet_id = u16::from_be_bytes([header[0], header[1]]);
        let type_flagged = header[2];
        let pt = type_flagged & 0x0f;
        let flags = type_flagged & 0xf0;
        let unencrypted = (flags & FLAG_UNENCRYPTED) != 0;
        let body = &raw[11..];
        tracing::debug!(
            pt,
            flags = format_args!("{flags:#04x}"),
            packet_id,
            body_len = body.len(),
            "ts recv datagram"
        );

        if pt == INIT1_PACKET_TYPE {
            return self.handle_init1(body).await;
        }

        let generation = match pt {
            PT_COMMAND => self.recv_gen_cmd,
            PT_COMMAND_LOW => self.recv_gen_low,
            PT_VOICE | PT_VOICE_WHISPER => {
                if let Some(prev) = self.last_voice_packet_id
                    && prev > 60_000
                    && packet_id < 5_000
                {
                    self.recv_gen_voice = self.recv_gen_voice.wrapping_add(1);
                }
                self.last_voice_packet_id = Some(packet_id);
                self.recv_gen_voice
            }
            _ => 0,
        };
        let dummy = !self.crypt.crypto_init_complete();
        let plaintext = self
            .crypt
            .decrypt(
                pt,
                packet_id,
                generation,
                header,
                body,
                mac,
                dummy,
                unencrypted,
            )
            .or_else(|_| {
                // Fallback to dummy key for early ACKs (like clientek ACK).
                self.crypt.decrypt(
                    pt,
                    packet_id,
                    generation,
                    header,
                    body,
                    mac,
                    true,
                    unencrypted,
                )
            })?;

        match pt {
            PT_ACK | PT_ACK_LOW if plaintext.len() >= 2 => {
                let acked = u16::from_be_bytes([plaintext[0], plaintext[1]]);
                let cmd_pt = if pt == PT_ACK {
                    PT_COMMAND
                } else {
                    PT_COMMAND_LOW
                };
                self.pending_acks.remove(&(cmd_pt, acked));
            }
            PT_PING => {
                self.send_pong(packet_id).await?;
            }
            PT_COMMAND | PT_COMMAND_LOW => {
                let ack_pt = if pt == PT_COMMAND { PT_ACK } else { PT_ACK_LOW };
                self.send_ack(ack_pt, packet_id).await?;
                self.enqueue_command_packet(pt, packet_id, flags, plaintext)
                    .await?;
            }
            PT_VOICE | PT_VOICE_WHISPER => {
                if let Some(pkt) = parse_s2c_voice_packet(&plaintext)
                    && pkt.client_id != self.client_id
                    && let Some(ref tx) = self.voice_tx
                    && tx.try_send(pkt).is_err()
                {
                    self.voice_dropped_packets = self.voice_dropped_packets.saturating_add(1);
                    if self.voice_dropped_packets.is_multiple_of(50) {
                        tracing::warn!(
                            dropped = self.voice_dropped_packets,
                            "bounded TeamSpeak voice receive queue full; dropping voice packets to protect protocol ACKs"
                        );
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    async fn handle_init1(&mut self, body: &[u8]) -> AppResult<()> {
        if body.is_empty() {
            return Ok(());
        }
        match body[0] {
            0x7f => {
                let start = build_init1_start();
                self.send_init1(&start).await?;
            }
            1 if body.len() == 21 => {
                let mut resp = Vec::with_capacity(25);
                resp.extend_from_slice(&INIT_VERSION.to_be_bytes());
                resp.push(0x02);
                resp.extend_from_slice(&body[1..21]);
                self.send_init1(&resp).await?;
            }
            3 if body.len() == 233 => {
                if let Some(cached) = self.answered_init3.clone() {
                    self.send_init1(&cached).await?;
                    return Ok(());
                }
                let level = u32::from_be_bytes([body[129], body[130], body[131], body[132]]);
                let y = TsCrypt::solve_rsa_challenge(body, 1, level)?;
                let alpha = self.crypt.new_alpha();
                let alpha_b64 = base64::engine::general_purpose::STANDARD.encode(alpha);
                let omega_b64 = self.crypt.identity.public_key_base64();
                let cmd = format!(
                    "clientinitiv alpha={} omega={} ot=1 ip=",
                    escape_ts(&alpha_b64),
                    escape_ts(&omega_b64),
                );
                let mut resp = Vec::with_capacity(5 + 232 + 64 + cmd.len());
                resp.extend_from_slice(&INIT_VERSION.to_be_bytes());
                resp.push(0x04);
                resp.extend_from_slice(&body[1..233]);
                resp.extend_from_slice(&y);
                resp.extend_from_slice(cmd.as_bytes());
                self.answered_init3 = Some(resp.clone());
                self.send_init1(&resp).await?;
            }
            _ => {}
        }
        Ok(())
    }

    async fn enqueue_command_packet(
        &mut self,
        pt: u8,
        packet_id: u16,
        flags: u8,
        data: Vec<u8>,
    ) -> AppResult<()> {
        let is_low = pt == PT_COMMAND_LOW;
        if is_low {
            self.low_queue.insert(packet_id, (flags, data));
        } else {
            self.cmd_queue.insert(packet_id, (flags, data));
        }

        loop {
            let next_id = if is_low {
                self.recv_next_low
            } else {
                self.recv_next_cmd
            };
            let removed = if is_low {
                self.low_queue.remove(&next_id)
            } else {
                self.cmd_queue.remove(&next_id)
            };
            let Some((pkt_flags, pkt_data)) = removed else {
                break;
            };
            if is_low {
                self.recv_next_low = next_id.wrapping_add(1);
                if self.recv_next_low == 0 {
                    self.recv_gen_low = self.recv_gen_low.wrapping_add(1);
                }
            } else {
                self.recv_next_cmd = next_id.wrapping_add(1);
                if self.recv_next_cmd == 0 {
                    self.recv_gen_cmd = self.recv_gen_cmd.wrapping_add(1);
                }
            }

            let is_frag = (pkt_flags & FLAG_FRAGMENTED) != 0;
            let is_comp = (pkt_flags & FLAG_COMPRESSED) != 0;
            let (frag_buf, frag_comp) = if is_low {
                (&mut self.low_frag, &mut self.low_frag_compressed)
            } else {
                (&mut self.cmd_frag, &mut self.cmd_frag_compressed)
            };

            let assembled = if !frag_buf.is_empty() {
                frag_buf.extend_from_slice(&pkt_data);
                if is_frag {
                    let full = std::mem::take(frag_buf);
                    let was_comp = *frag_comp;
                    *frag_comp = false;
                    Some((full, was_comp))
                } else {
                    None
                }
            } else if is_frag {
                frag_buf.extend_from_slice(&pkt_data);
                *frag_comp = is_comp;
                None
            } else {
                Some((pkt_data, is_comp))
            };

            if let Some((raw_cmd, compressed)) = assembled {
                let plain = if compressed {
                    quicklz::decompress(&raw_cmd)?
                } else {
                    raw_cmd
                };
                let text = String::from_utf8_lossy(&plain).into_owned();
                self.handle_command_text(&text).await?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    async fn handle_command_text(&mut self, text: &str) -> AppResult<()> {
        let trimmed = text.trim();
        let (cmd_name, rest) = trimmed.split_once(' ').unwrap_or((trimmed, ""));
        tracing::debug!(cmd_name, len = trimmed.len(), "ts recv command");
        let rows = parse_query_rows(rest);
        let first = rows.first().cloned().unwrap_or_default();

        match cmd_name {
            "initivexpand2" => {
                self.init_done = true;
                self.last_init_datagram = None;
                let license = first.get("l").cloned().unwrap_or_default();
                let omega = first.get("omega").cloned().unwrap_or_default();
                let proof = first.get("proof").cloned().unwrap_or_default();
                let beta = first.get("beta").cloned().unwrap_or_default();

                let (temp_pub, temp_priv) = generate_temporary_key();
                let ek_b64 = base64::engine::general_purpose::STANDARD.encode(temp_pub);
                let beta_bytes = base64::engine::general_purpose::STANDARD
                    .decode(&beta)
                    .unwrap_or_default();
                let mut to_sign = [0u8; 86];
                to_sign[..32].copy_from_slice(&temp_pub);
                let copy_len = beta_bytes.len().min(54);
                to_sign[32..32 + copy_len].copy_from_slice(&beta_bytes[..copy_len]);
                let sig = self.crypt.identity.sign_sha256(&to_sign);
                let sig_b64 = base64::engine::general_purpose::STANDARD.encode(sig);

                let ek_cmd = format!(
                    "clientek ek={} proof={}",
                    escape_ts(&ek_b64),
                    escape_ts(&sig_b64)
                );
                self.send_command(PT_COMMAND, ek_cmd.as_bytes(), true)
                    .await?;

                if let Err(err) = self
                    .crypt
                    .init_crypto_ed25519(&license, &omega, &proof, &beta, &temp_priv)
                {
                    tracing::error!(error = %err, "init_crypto_ed25519 failed");
                    self.fail_handshake(err);
                    return Ok(());
                }
                tracing::debug!(
                    license_len = license.len(),
                    beta_len = beta_bytes.len(),
                    "init_crypto_ed25519 succeeded, sending clientinit"
                );
                self.send_client_init().await?;
            }
            "clientinitiv" => {
                self.init_done = true;
                self.last_init_datagram = None;
                let alpha = first.get("alpha").cloned().unwrap_or_default();
                let beta = first.get("beta").cloned().unwrap_or_default();
                let omega = first.get("omega").cloned().unwrap_or_default();
                if let Err(err) = self.crypt.init_crypto_p256(&alpha, &beta, &omega) {
                    self.fail_handshake(err);
                    return Ok(());
                }
                self.send_client_init().await?;
            }
            "initserver" => {
                let aclid = first
                    .get("aclid")
                    .and_then(|v| v.parse::<u16>().ok())
                    .unwrap_or(0);
                if aclid == 0 {
                    self.fail_handshake(AppError::service_unavailable(
                        "initserver sem aclid válido",
                    ));
                    return Ok(());
                }
                self.client_id = aclid;
                {
                    let mut dir = self
                        .directory
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    dir.client_id = aclid;
                    dir.server_version = first.get("virtualserver_version").cloned();
                    if let Some(exts) = first
                        .get("virtualserver_extensions")
                        .or_else(|| first.get("extensions"))
                    {
                        dir.server_extensions = exts
                            .split([',', ' ', ';'])
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_ascii_lowercase)
                            .collect();
                    }
                }
                tracing::info!(client_id = aclid, "connected to TeamSpeak server");
                if let Some(tx) = self.connected_tx.take() {
                    let _ = tx.send(Ok(aclid));
                }
            }
            "channellist" => {
                let channels: Vec<TsChannel> = {
                    let mut dir = self
                        .directory
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    for row in rows {
                        if let Some(cid) = row.get("cid") {
                            dir.channels.insert(
                                cid.clone(),
                                TsChannel {
                                    id: cid.clone(),
                                    name: row.get("channel_name").cloned().unwrap_or_default(),
                                    parent_id: row
                                        .get("pid")
                                        .cloned()
                                        .unwrap_or_else(|| "0".to_owned()),
                                },
                            );
                        }
                    }
                    dir.channels.values().cloned().collect()
                };
                if let Some(ref tx) = self.events_tx {
                    let _ = tx.send(TsLiveEvent::DirectoryUpdated(channels));
                }
            }
            "notifycliententerview" => {
                let channels: Vec<TsChannel> = {
                    let mut dir = self
                        .directory
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    for row in rows {
                        if let Some(clid) = row.get("clid").and_then(|v| v.parse::<u64>().ok()) {
                            let cid = row
                                .get("ctid")
                                .or_else(|| row.get("cid"))
                                .cloned()
                                .unwrap_or_else(|| "0".to_owned());
                            if clid == u64::from(dir.client_id) {
                                dir.channel_id = Some(cid.clone());
                                if let Some(uid) = row.get("client_unique_identifier")
                                    && !uid.is_empty()
                                {
                                    dir.own_uid = Some(uid.clone());
                                }
                            }
                            dir.users.insert(
                                clid,
                                TsUser {
                                    id: clid,
                                    uid: row
                                        .get("client_unique_identifier")
                                        .cloned()
                                        .unwrap_or_default(),
                                    name: row.get("client_nickname").cloned().unwrap_or_default(),
                                    channel_id: cid,
                                },
                            );
                        }
                    }
                    dir.channels.values().cloned().collect()
                };
                if let Some(ref tx) = self.events_tx {
                    let _ = tx.send(TsLiveEvent::DirectoryUpdated(channels));
                }
            }
            "notifyclientleftview" => {
                let channels: Vec<TsChannel> = {
                    let mut dir = self
                        .directory
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    for row in rows {
                        if let Some(clid) = row.get("clid").and_then(|v| v.parse::<u64>().ok()) {
                            dir.users.remove(&clid);
                        }
                    }
                    dir.channels.values().cloned().collect()
                };
                if let Some(ref tx) = self.events_tx {
                    let _ = tx.send(TsLiveEvent::DirectoryUpdated(channels));
                }
            }
            "notifyclientmoved" => {
                let channels: Vec<TsChannel> = {
                    let mut dir = self
                        .directory
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    for row in rows {
                        if let Some(clid) = row.get("clid").and_then(|v| v.parse::<u64>().ok())
                            && let Some(ctid) = row.get("ctid")
                        {
                            if clid == u64::from(dir.client_id) {
                                dir.channel_id = Some(ctid.clone());
                            }
                            if let Some(user) = dir.users.get_mut(&clid) {
                                user.channel_id.clone_from(ctid);
                            }
                        }
                    }
                    dir.channels.values().cloned().collect()
                };
                if let Some(ref tx) = self.events_tx {
                    let _ = tx.send(TsLiveEvent::DirectoryUpdated(channels));
                }
            }
            "notifytextmessage" => {
                let invoker_id = first
                    .get("invokerid")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0);
                if invoker_id != 0 && invoker_id != u64::from(self.client_id) {
                    let target_mode = first
                        .get("targetmode")
                        .and_then(|v| v.parse::<u8>().ok())
                        .unwrap_or(2);
                    let sender_uid = first.get("invokeruid").cloned().unwrap_or_default();
                    let invoker_name = first.get("invokername").cloned().unwrap_or_default();
                    let message = first.get("msg").cloned().unwrap_or_default();
                    if let Some(ref tx) = self.events_tx {
                        let _ = tx.send(TsLiveEvent::TextMessage {
                            invoker_id,
                            invoker_uid: sender_uid,
                            invoker_name,
                            message,
                            target_mode,
                        });
                    }
                }
            }
            "notifystreamstarted"
            | "notifystreaminfo"
            | "notifystreamstopped"
            | "notifyjoinstreamrequest"
            | "notifystreamsignaling"
            | "notifystreamclientleft" => {
                if let Some(notif) = parse_stream_notification(trimmed)
                    && let Some(ref tx) = self.events_tx
                {
                    let _ = tx.send(TsLiveEvent::StreamNotification(notif));
                }
            }
            "notifystartupload" => {
                if let Some(tx) = self.pending_ft_upload.take() {
                    let _ = tx.send(Ok(first.clone()));
                }
            }
            "error" => {
                let id = first.get("id").map_or("0", String::as_str);
                if id != "0" {
                    let msg = first.get("msg").cloned().unwrap_or_default();
                    tracing::warn!(error_id = id, msg, "TeamSpeak server error");
                    let err_text = format!("Erro TeamSpeak ({id}): {msg}");
                    if self.connected_tx.is_some() {
                        self.fail_handshake(AppError::service_unavailable(err_text.clone()));
                    }
                    if let Some((_, tx)) = self.pending_response.take() {
                        let _ = tx.send(Err(AppError::service_unavailable(err_text.clone())));
                    }
                    if let Some(tx) = self.pending_ft_upload.take() {
                        let _ = tx.send(Err(AppError::service_unavailable(err_text)));
                    }
                } else if let Some((collected, tx)) = self.pending_response.take() {
                    let _ = tx.send(Ok(collected));
                }
            }
            other => {
                if !other.starts_with("notify")
                    && let Some((ref mut collected, _)) = self.pending_response
                {
                    collected.extend(rows);
                }
            }
        }
        Ok(())
    }

    async fn send_client_init(&mut self) -> AppResult<()> {
        let pub_b64 = self.crypt.identity.public_key_base64();
        let hwid =
            base64::engine::general_purpose::STANDARD.encode(Sha1::digest(pub_b64.as_bytes()));
        let cmd = build_client_init_command(
            &self.opts.nickname,
            &self.opts.default_channel,
            &self.opts.default_channel_password,
            &self.opts.server_password,
            self.crypt.identity.offset,
            &hwid,
        );
        self.send_command(PT_COMMAND, cmd.as_bytes(), false).await
    }
}

/// Builds the `clientinit` command string.
///
/// Omits `client_default_channel` and `client_default_channel_password` when no default channel
/// is configured so the `TeamSpeak` server places the bot in the server's default channel without
/// attempting a channel lookup that could reject an empty value.
pub fn build_client_init_command(
    nickname: &str,
    default_channel: &str,
    default_channel_password: &str,
    server_password: &str,
    key_offset: u64,
    hwid: &str,
) -> String {
    use std::fmt::Write as _;

    let server_pw = hash_ts_password(server_password);
    let trimmed_channel = default_channel.trim();
    let mut cmd = format!(
        "clientinit client_nickname={} client_version={} client_platform={} \
         client_input_hardware=1 client_output_hardware=1",
        escape_ts(nickname),
        escape_ts(CLIENT_VERSION),
        escape_ts(CLIENT_PLATFORM),
    );
    if !trimmed_channel.is_empty() {
        let channel_pw = hash_ts_password(default_channel_password);
        let _ = write!(
            cmd,
            " client_default_channel={} client_default_channel_password={}",
            escape_ts(trimmed_channel),
            escape_ts(&channel_pw),
        );
    }
    let _ = write!(
        cmd,
        " client_server_password={} client_meta_data= \
         client_version_sign={} client_key_offset={} client_nickname_phonetic= \
         client_default_token= hwid={}",
        escape_ts(&server_pw),
        escape_ts(CLIENT_VERSION_SIGN),
        key_offset,
        escape_ts(hwid),
    );
    cmd
}

fn build_init1_start() -> Vec<u8> {
    let mut out = vec![0u8; 21];
    out[0..4].copy_from_slice(&INIT_VERSION.to_be_bytes());
    out[4] = 0x00;
    let now_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    #[allow(clippy::cast_possible_truncation)]
    let clamped = now_sec.min(u64::from(u32::MAX)) as u32;
    out[5..9].copy_from_slice(&clamped.to_be_bytes());
    let mut rng = [0u8; 4];
    rand::rng().fill_bytes(&mut rng);
    out[9..13].copy_from_slice(&rng);
    out
}

fn hash_ts_password(password: &str) -> String {
    if password.is_empty() {
        return String::new();
    }
    base64::engine::general_purpose::STANDARD.encode(Sha1::digest(password.as_bytes()))
}

/// Parses a decrypted `TeamSpeak` S2C `PT_VOICE` / `PT_VOICE_WHISPER` plaintext payload.
///
/// S2C voice plaintext layout (5-byte header):
/// `[voice_packet_id: u16 BE][sender_client_id: u16 BE][codec: u8][opus_payload..]`
///
/// An empty `opus_payload` indicates end-of-speech (speaker stopped talking).
fn parse_s2c_voice_packet(plaintext: &[u8]) -> Option<RawTeamspeakVoicePacket> {
    if plaintext.len() < 5 {
        return None;
    }
    let client_id = u16::from_be_bytes([plaintext[2], plaintext[3]]);
    let codec = plaintext[4];
    let opus_payload = plaintext[5..].to_vec();
    Some(RawTeamspeakVoicePacket {
        client_id,
        codec,
        opus_payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_s2c_voice_packet_five_byte_header() {
        // [voice_id=0x0102][client_id=0x0007][codec=4 (Opus Voice)][opus bytes...]
        let raw = [0x01, 0x02, 0x00, 0x07, 0x04, 0xAA, 0xBB, 0xCC];
        let pkt = parse_s2c_voice_packet(&raw).expect("valid S2C voice packet");
        assert_eq!(pkt.client_id, 7);
        assert_eq!(pkt.codec, 4);
        assert_eq!(pkt.opus_payload, vec![0xAA, 0xBB, 0xCC]);

        // End-of-speech marker has 5-byte header and empty Opus payload.
        let eos = [0x01, 0x03, 0x00, 0x07, 0x04];
        let eos_pkt = parse_s2c_voice_packet(&eos).expect("valid EOS packet");
        assert_eq!(eos_pkt.client_id, 7);
        assert_eq!(eos_pkt.codec, 4);
        assert_eq!(eos_pkt.opus_payload, [] as [u8; 0]);

        // Truncated packet (< 5 bytes) is ignored.
        assert!(parse_s2c_voice_packet(&[0x01, 0x02, 0x00, 0x07]).is_none());
    }

    #[test]
    fn client_init_omits_default_channel_when_unconfigured() {
        let without_channel = build_client_init_command("Pentelho", "", "", "", 10, "hwid123");
        assert!(
            !without_channel.contains("client_default_channel="),
            "clientinit must omit client_default_channel when unconfigured: {without_channel}"
        );
        assert!(
            !without_channel.contains("client_default_channel_password="),
            "clientinit must omit client_default_channel_password when unconfigured: {without_channel}"
        );

        let whitespace_only = build_client_init_command("Pentelho", "   ", "pw", "", 10, "hwid123");
        assert!(!whitespace_only.contains("client_default_channel="));

        let with_channel =
            build_client_init_command("Pentelho", "Sala Principal", "", "", 10, "hwid123");
        assert!(with_channel.contains("client_default_channel=Sala\\sPrincipal"));
        assert!(with_channel.contains("client_default_channel_password="));
    }
}
