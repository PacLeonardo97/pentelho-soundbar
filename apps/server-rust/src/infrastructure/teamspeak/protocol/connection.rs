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
    UserPresence {
        kind: &'static str,
        user: TsUser,
    },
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

mod session;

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
        received_at: std::time::Instant::now(),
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
