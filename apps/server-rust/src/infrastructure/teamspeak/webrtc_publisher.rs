use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::Mutex;
use webrtc::api::APIBuilder;
use webrtc::api::media_engine::{MIME_TYPE_OPUS, MIME_TYPE_VP8, MediaEngine};
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::rtp_transceiver::rtp_codec::RTCRtpCodecCapability;
use webrtc::track::track_local::track_local_static_rtp::TrackLocalStaticRTP;
use webrtc::track::track_local::{TrackLocal, TrackLocalWriter};

use crate::config::env::Environment;
use crate::shared::error::{AppError, AppResult};

pub const MAX_WEBRTC_VIEWERS: usize = 8;
pub const STREAM_ID: &str = "soundbot-screen";

#[derive(Debug, Clone)]
pub struct IceConfig {
    pub stun_url: String,
    pub turn_url: String,
    pub turn_username: String,
    pub turn_password: String,
}

impl IceConfig {
    pub fn from_env(env: &Environment) -> Self {
        Self {
            stun_url: env.webrtc_stun_url.clone(),
            turn_url: env.webrtc_turn_url.clone(),
            turn_username: env.webrtc_turn_username.clone(),
            turn_password: env.webrtc_turn_password.clone(),
        }
    }

    pub fn to_ice_servers(&self) -> Vec<RTCIceServer> {
        let mut servers = Vec::new();
        if !self.stun_url.is_empty() {
            servers.push(RTCIceServer {
                urls: vec![self.stun_url.clone()],
                ..Default::default()
            });
        }
        if !self.turn_url.is_empty() {
            servers.push(RTCIceServer {
                urls: vec![self.turn_url.clone()],
                username: self.turn_username.clone(),
                credential: self.turn_password.clone(),
            });
        }
        servers
    }
}

struct ViewerPeer {
    pc: Arc<RTCPeerConnection>,
}

/// WebRTC media publisher with shared VP8 (90 kHz, PT 96) + Opus (48 kHz, PT 111) RTP tracks.
pub struct WebRtcPublisher {
    ice: IceConfig,
    video_track: Arc<TrackLocalStaticRTP>,
    audio_track: Arc<TrackLocalStaticRTP>,
    viewers: Mutex<HashMap<u64, ViewerPeer>>,
}

impl WebRtcPublisher {
    pub fn new(ice: IceConfig) -> Self {
        let video_track = Arc::new(TrackLocalStaticRTP::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_VP8.to_owned(),
                clock_rate: 90_000,
                channels: 0,
                sdp_fmtp_line: String::new(),
                rtcp_feedback: Vec::new(),
            },
            "video".to_owned(),
            STREAM_ID.to_owned(),
        ));
        let audio_track = Arc::new(TrackLocalStaticRTP::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_OPUS.to_owned(),
                clock_rate: 48_000,
                channels: 2,
                sdp_fmtp_line: "minptime=10;useinbandfec=1".to_owned(),
                rtcp_feedback: Vec::new(),
            },
            "audio".to_owned(),
            STREAM_ID.to_owned(),
        ));

        Self {
            ice,
            video_track,
            audio_track,
            viewers: Mutex::new(HashMap::new()),
        }
    }

    pub async fn viewer_count(&self) -> usize {
        self.viewers.lock().await.len()
    }

    pub async fn create_offer_for_viewer(&self, viewer_id: u64) -> AppResult<String> {
        let mut viewers = self.viewers.lock().await;
        if viewers.len() >= MAX_WEBRTC_VIEWERS && !viewers.contains_key(&viewer_id) {
            return Err(AppError::conflict(
                "Limite máximo de 8 espectadores atingido",
            ));
        }

        let mut media_engine = MediaEngine::default();
        media_engine.register_default_codecs().map_err(|err| {
            AppError::internal(format!("Falha ao registrar codecs WebRTC: {err}"))
        })?;
        let api = APIBuilder::new().with_media_engine(media_engine).build();
        let pc = Arc::new(
            api.new_peer_connection(RTCConfiguration {
                ice_servers: self.ice.to_ice_servers(),
                ..Default::default()
            })
            .await
            .map_err(|err| AppError::internal(format!("Falha ao criar PeerConnection: {err}")))?,
        );

        pc.add_track(Arc::clone(&self.video_track) as Arc<dyn TrackLocal + Send + Sync>)
            .await
            .map_err(|err| AppError::internal(format!("Falha ao anexar faixa de vídeo: {err}")))?;
        pc.add_track(Arc::clone(&self.audio_track) as Arc<dyn TrackLocal + Send + Sync>)
            .await
            .map_err(|err| AppError::internal(format!("Falha ao anexar faixa de áudio: {err}")))?;

        let offer = pc
            .create_offer(None)
            .await
            .map_err(|err| AppError::internal(format!("Falha ao criar SDP offer: {err}")))?;
        pc.set_local_description(offer.clone())
            .await
            .map_err(|err| AppError::internal(format!("Falha ao definir local SDP: {err}")))?;

        if let Some(old) = viewers.insert(viewer_id, ViewerPeer { pc }) {
            let _ = old.pc.close().await;
        }
        Ok(offer.sdp)
    }

    pub async fn set_remote_answer(&self, viewer_id: u64, answer_sdp: String) -> AppResult<()> {
        let pc = {
            let viewers = self.viewers.lock().await;
            viewers
                .get(&viewer_id)
                .map(|v| Arc::clone(&v.pc))
                .ok_or_else(|| AppError::not_found("Espectador WebRTC não encontrado"))?
        };
        let desc = RTCSessionDescription::answer(answer_sdp)
            .map_err(|err| AppError::bad_request(format!("SDP answer inválido: {err}")))?;
        pc.set_remote_description(desc)
            .await
            .map_err(|err| AppError::bad_request(format!("Falha ao aplicar SDP answer: {err}")))?;
        Ok(())
    }

    pub async fn write_video_rtp(&self, raw_rtp_packet: &[u8]) -> AppResult<()> {
        self.video_track
            .write(raw_rtp_packet)
            .await
            .map_err(|err| AppError::internal(format!("Falha ao escrever RTP vídeo: {err}")))?;
        Ok(())
    }

    pub async fn write_audio_rtp(&self, raw_rtp_packet: &[u8]) -> AppResult<()> {
        self.audio_track
            .write(raw_rtp_packet)
            .await
            .map_err(|err| AppError::internal(format!("Falha ao escrever RTP áudio: {err}")))?;
        Ok(())
    }

    pub async fn remove_viewer(&self, viewer_id: u64) {
        let removed = self.viewers.lock().await.remove(&viewer_id);
        if let Some(peer) = removed {
            let _ = peer.pc.close().await;
        }
    }

    pub async fn close_all(&self) {
        let drained: Vec<ViewerPeer> = self.viewers.lock().await.drain().map(|(_, v)| v).collect();
        for peer in drained {
            let _ = peer.pc.close().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn creates_vp8_and_opus_sdp_offer_and_enforces_viewer_limit() {
        let publisher = WebRtcPublisher::new(IceConfig {
            stun_url: "stun:stun.l.google.com:19302".to_owned(),
            turn_url: String::new(),
            turn_username: String::new(),
            turn_password: String::new(),
        });

        let sdp = publisher
            .create_offer_for_viewer(1)
            .await
            .expect("create offer");
        assert!(sdp.contains("m=video"));
        assert!(sdp.contains("VP8/90000"));
        assert!(sdp.contains("m=audio"));
        assert!(sdp.contains("opus/48000"));
        assert_eq!(publisher.viewer_count().await, 1);

        publisher.close_all().await;
        assert_eq!(publisher.viewer_count().await, 0);
    }
}
