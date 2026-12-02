use std::collections::HashMap;

use serde_json::{Value, json};

use crate::infrastructure::teamspeak::escape::{escape_ts, parse_query_rows};
use crate::shared::error::{AppError, AppResult};

/// Maximum `TeamSpeak` 6 command line length enforced by the server.
pub const MAX_TS6_COMMAND_LINE_BYTES: usize = 9_150;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamNotification {
    StreamStarted {
        stream_id: String,
        owner_client_id: u64,
        name: String,
    },
    StreamInfo {
        stream_id: String,
        owner_client_id: u64,
        name: String,
    },
    StreamStopped {
        stream_id: String,
        reason: u32,
    },
    JoinStreamRequest {
        stream_id: String,
        viewer_client_id: u64,
        message: String,
        is_remove: bool,
    },
    StreamSignaling {
        stream_id: String,
        from_client_id: u64,
        json: String,
    },
    StreamClientLeft {
        stream_id: String,
        viewer_client_id: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedSignal {
    Answer(String),
    IceCandidate {
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    },
    Unknown,
}

/// Builds the `TeamSpeak` 6 `setupstream` command with all 7 mandatory parameters
/// (`type=2` screen, `accessibility=1` public, `mode=1` p2p, `viewer_limit=0`).
pub fn build_setup_stream_cmd(name: &str, bitrate_bps: u32, audio: bool) -> AppResult<String> {
    let audio_flag = i32::from(audio);
    let cmd = format!(
        "setupstream name={} type=2 bitrate={bitrate_bps} accessibility=1 mode=1 viewer_limit=0 audio={audio_flag}",
        escape_ts(name)
    );
    ensure_line_limit(&cmd)?;
    Ok(cmd)
}

/// Builds `stopstream id=<id> reason=0`.
pub fn build_stop_stream_cmd(stream_id: &str) -> AppResult<String> {
    let cmd = format!("stopstream id={} reason=0", escape_ts(stream_id));
    ensure_line_limit(&cmd)?;
    Ok(cmd)
}

/// Builds `respondjoinstreamrequest id=<id> clid=<viewer> msg= offer=<sdp> decision=<0|1>`.
pub fn build_respond_join_stream_cmd(
    stream_id: &str,
    viewer_client_id: u64,
    offer_sdp: &str,
    accepted: bool,
) -> AppResult<String> {
    let decision = i32::from(accepted);
    let offer = if accepted { offer_sdp } else { "" };
    let cmd = format!(
        "respondjoinstreamrequest id={} clid={viewer_client_id} msg= offer={} decision={decision}",
        escape_ts(stream_id),
        escape_ts(offer),
    );
    ensure_line_limit(&cmd)?;
    Ok(cmd)
}

/// Builds `streamsignaling id=<id> clid=<viewer> json=<json>`.
pub fn build_stream_signaling_cmd(
    stream_id: &str,
    target_client_id: u64,
    json_payload: &str,
) -> AppResult<String> {
    let cmd = format!(
        "streamsignaling id={} clid={target_client_id} json={}",
        escape_ts(stream_id),
        escape_ts(json_payload),
    );
    ensure_line_limit(&cmd)?;
    Ok(cmd)
}

pub fn encode_ice_candidate_signal(
    candidate: &str,
    sdp_mid: Option<&str>,
    sdp_mline_index: Option<u16>,
) -> String {
    json!({
        "cmd": "iceCandidate",
        "args": {
            "sdp": candidate,
            "mid": sdp_mid,
            "mLine": sdp_mline_index,
        }
    })
    .to_string()
}

pub fn parse_signaling_json(raw: &str) -> ParsedSignal {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return ParsedSignal::Unknown;
    };
    let Some(cmd) = val.get("cmd").and_then(Value::as_str) else {
        return ParsedSignal::Unknown;
    };
    let args = val.get("args");
    match cmd {
        "answer" => args
            .and_then(|a| a.get("answer"))
            .and_then(Value::as_str)
            .map_or(ParsedSignal::Unknown, |sdp| {
                ParsedSignal::Answer(sdp.to_owned())
            }),
        "iceCandidate" => {
            let Some(sdp) = args.and_then(|a| a.get("sdp")).and_then(Value::as_str) else {
                return ParsedSignal::Unknown;
            };
            let sdp_mid = args
                .and_then(|a| a.get("mid"))
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let sdp_mline_index = args
                .and_then(|a| a.get("mLine"))
                .and_then(Value::as_u64)
                .and_then(|n| u16::try_from(n).ok());
            ParsedSignal::IceCandidate {
                candidate: sdp.to_owned(),
                sdp_mid,
                sdp_mline_index,
            }
        }
        _ => ParsedSignal::Unknown,
    }
}

pub fn parse_stream_notification(line: &str) -> Option<StreamNotification> {
    let (event, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
    let row = parse_query_rows(rest)
        .into_iter()
        .next()
        .unwrap_or_default();

    match event {
        "notifystreamstarted" => {
            let id = get_str(&row, "id");
            if id.is_empty() {
                return None;
            }
            Some(StreamNotification::StreamStarted {
                stream_id: id,
                owner_client_id: get_u64(&row, "clid"),
                name: get_str(&row, "name"),
            })
        }
        "notifystreaminfo" => {
            let id = get_str(&row, "id");
            if id.is_empty() {
                return None;
            }
            Some(StreamNotification::StreamInfo {
                stream_id: id,
                owner_client_id: get_u64(&row, "clid"),
                name: get_str(&row, "name"),
            })
        }
        "notifystreamstopped" => Some(StreamNotification::StreamStopped {
            stream_id: get_str(&row, "id"),
            reason: u32::try_from(get_u64(&row, "reason")).unwrap_or(0),
        }),
        "notifyjoinstreamrequest" => Some(StreamNotification::JoinStreamRequest {
            stream_id: get_str(&row, "id"),
            viewer_client_id: get_u64(&row, "clid"),
            message: get_str(&row, "msg"),
            is_remove: row.get("is_remove").is_some_and(|v| v == "1"),
        }),
        "notifystreamsignaling" => Some(StreamNotification::StreamSignaling {
            stream_id: get_str(&row, "id"),
            from_client_id: get_u64(&row, "clid"),
            json: get_str(&row, "json"),
        }),
        "notifystreamclientleft" => Some(StreamNotification::StreamClientLeft {
            stream_id: get_str(&row, "id"),
            viewer_client_id: get_u64(&row, "clid"),
        }),
        _ => None,
    }
}

fn ensure_line_limit(cmd: &str) -> AppResult<()> {
    if cmd.len() > MAX_TS6_COMMAND_LINE_BYTES {
        return Err(AppError::bad_request(
            "Comando de sinalização TeamSpeak excede o limite de 9150 bytes",
        ));
    }
    Ok(())
}

fn get_str(row: &HashMap<String, String>, key: &str) -> String {
    row.get(key).cloned().unwrap_or_default()
}

fn get_u64(row: &HashMap<String, String>, key: &str) -> u64 {
    row.get(key)
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_parses_ts6_stream_signaling() {
        let setup = build_setup_stream_cmd("Movie Night", 1_500_000, true).expect("setup");
        assert_eq!(
            setup,
            "setupstream name=Movie\\sNight type=2 bitrate=1500000 accessibility=1 mode=1 viewer_limit=0 audio=1"
        );

        let join =
            parse_stream_notification("notifyjoinstreamrequest id=abc clid=7 msg= is_remove=0")
                .expect("join notification");
        assert_eq!(
            join,
            StreamNotification::JoinStreamRequest {
                stream_id: "abc".to_owned(),
                viewer_client_id: 7,
                message: String::new(),
                is_remove: false,
            }
        );

        let answer = parse_signaling_json(r#"{"cmd":"answer","args":{"answer":"v=0\r\n"}}"#);
        assert_eq!(answer, ParsedSignal::Answer("v=0\r\n".to_owned()));

        let cand_json = encode_ice_candidate_signal(
            "candidate:1 1 UDP 1 1.2.3.4 9 typ host",
            Some("0"),
            Some(0),
        );
        assert_eq!(
            parse_signaling_json(&cand_json),
            ParsedSignal::IceCandidate {
                candidate: "candidate:1 1 UDP 1 1.2.3.4 9 typ host".to_owned(),
                sdp_mid: Some("0".to_owned()),
                sdp_mline_index: Some(0),
            }
        );

        let oversize = "a".repeat(MAX_TS6_COMMAND_LINE_BYTES + 1);
        assert!(build_stream_signaling_cmd("abc", 7, &oversize).is_err());
    }
}
