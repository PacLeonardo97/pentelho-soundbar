use std::collections::HashMap;

use crate::infrastructure::teamspeak::escape::{escape_ts, parse_query_rows};
use crate::shared::error::{AppError, AppResult};

/// Maximum `TeamSpeak` 6 command line length enforced by the server.
pub const MAX_TS6_COMMAND_LINE_BYTES: usize = 9_150;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamNotification {
    StreamInfo {
        stream_id: String,
        channel_id: String,
        owner_client_id: u64,
    },
    StreamStopped {
        stream_id: String,
    },
    JoinStreamRequest {
        stream_id: String,
        viewer_client_id: u64,
        viewer_uid: String,
    },
    StreamSignaling {
        stream_id: String,
        from_client_id: u64,
        kind: String,
        payload: String,
    },
}

pub fn build_setup_stream_cmd(channel_id: u64, title: &str) -> AppResult<String> {
    let cmd = format!("setupstream cid={channel_id} name={}", escape_ts(title));
    ensure_line_limit(&cmd)?;
    Ok(cmd)
}

pub fn build_stop_stream_cmd(stream_id: &str) -> AppResult<String> {
    let cmd = format!("stopstream stream_id={}", escape_ts(stream_id));
    ensure_line_limit(&cmd)?;
    Ok(cmd)
}

pub fn build_respond_join_stream_cmd(
    stream_id: &str,
    viewer_client_id: u64,
    accepted: bool,
) -> AppResult<String> {
    let accept_flag = i32::from(accepted);
    let cmd = format!(
        "respondjoinstreamrequest stream_id={} clid={viewer_client_id} accepted={accept_flag}",
        escape_ts(stream_id)
    );
    ensure_line_limit(&cmd)?;
    Ok(cmd)
}

pub fn build_stream_signaling_cmd(
    stream_id: &str,
    target_client_id: u64,
    kind: &str,
    payload: &str,
) -> AppResult<String> {
    let cmd = format!(
        "streamsignaling stream_id={} clid={target_client_id} type={} payload={}",
        escape_ts(stream_id),
        escape_ts(kind),
        escape_ts(payload),
    );
    ensure_line_limit(&cmd)?;
    Ok(cmd)
}

pub fn build_request_stream_info_cmd(channel_id: u64) -> String {
    format!("requeststreaminfo cid={channel_id}")
}

pub fn parse_stream_notification(line: &str) -> Option<StreamNotification> {
    let (event, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
    let row = parse_query_rows(rest)
        .into_iter()
        .next()
        .unwrap_or_default();

    match event {
        "notifystreaminfo" => Some(StreamNotification::StreamInfo {
            stream_id: get_str(&row, "stream_id"),
            channel_id: get_str(&row, "cid"),
            owner_client_id: get_u64(&row, "clid"),
        }),
        "notifystreamstopped" => Some(StreamNotification::StreamStopped {
            stream_id: get_str(&row, "stream_id"),
        }),
        "notifyjoinstreamrequest" => Some(StreamNotification::JoinStreamRequest {
            stream_id: get_str(&row, "stream_id"),
            viewer_client_id: get_u64(&row, "clid"),
            viewer_uid: get_str(&row, "client_unique_identifier"),
        }),
        "notifystreamsignaling" => Some(StreamNotification::StreamSignaling {
            stream_id: get_str(&row, "stream_id"),
            from_client_id: get_u64(&row, "clid"),
            kind: get_str(&row, "type"),
            payload: get_str(&row, "payload"),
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
        let setup = build_setup_stream_cmd(42, "Movie Night").expect("setup");
        assert_eq!(setup, "setupstream cid=42 name=Movie\\sNight");

        let join = parse_stream_notification(
            "notifyjoinstreamrequest stream_id=abc clid=7 client_unique_identifier=uid123",
        )
        .expect("join notification");
        assert_eq!(
            join,
            StreamNotification::JoinStreamRequest {
                stream_id: "abc".to_owned(),
                viewer_client_id: 7,
                viewer_uid: "uid123".to_owned(),
            }
        );

        let oversize = "a".repeat(MAX_TS6_COMMAND_LINE_BYTES + 1);
        assert!(build_stream_signaling_cmd("abc", 7, "offer", &oversize).is_err());
    }
}
