use crate::config::constants::{TORRENT_MAX_FILES, TORRENT_MAX_PIECE_BYTES, TORRENT_MAX_PIECES};
use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMagnet {
    pub raw: String,
    pub info_hash: String,
    pub display_name: Option<String>,
    pub exact_length: Option<u64>,
    pub trackers: Vec<String>,
}

impl ParsedMagnet {
    /// Builds a canonical `magnet:?xt=urn:btih:<40-char-hex>` URI that `librqbit`
    /// always parses cleanly (avoiding `librqbit`'s uppercase-only Base32 restriction
    /// and case-sensitive `urn:btih:` prefix check).
    pub fn canonical_uri(&self) -> String {
        let mut uri = format!("magnet:?xt=urn:btih:{}", self.info_hash);
        if let Some(ref name) = self.display_name {
            uri.push_str("&dn=");
            uri.push_str(&percent_encode_component(name));
        }
        for tracker in &self.trackers {
            uri.push_str("&tr=");
            uri.push_str(&percent_encode_component(tracker));
        }
        uri
    }
}

/// Validates and parses a `magnet:?` URI (supports 40-char hex or 32-char Base32 BTIH,
/// optional `dn`/`xl`/`tr`, and trackerless magnets).
pub fn parse_magnet(raw: &str) -> AppResult<ParsedMagnet> {
    let trimmed = raw.trim();
    if trimmed.len() > 8_192 {
        return Err(AppError::bad_request(
            "Magnet link excede o limite de tamanho",
        ));
    }
    let query = trimmed
        .strip_prefix("magnet:?")
        .ok_or_else(|| AppError::bad_request("Magnet link inválido"))?;

    let mut info_hash: Option<String> = None;
    let mut display_name: Option<String> = None;
    let mut exact_length: Option<u64> = None;
    let mut trackers = Vec::new();

    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let Some((key, raw_val)) = pair.split_once('=') else {
            continue;
        };
        let val = percent_decode(raw_val);
        match key {
            "xt" => {
                if let Some(btih) = val
                    .strip_prefix("urn:btih:")
                    .or_else(|| val.strip_prefix("URN:BTIH:"))
                    && let Some(hex_hash) = normalize_btih(btih)
                {
                    info_hash = Some(hex_hash);
                }
            }
            "dn" => {
                let cleaned = val.trim().to_owned();
                if !cleaned.is_empty() {
                    display_name = Some(cleaned);
                }
            }
            "xl" => {
                if let Ok(len) = val.parse::<u64>()
                    && len > 0
                {
                    exact_length = Some(len);
                }
            }
            "tr" if !val.is_empty() => {
                trackers.push(val);
            }
            _ => {}
        }
    }

    let info_hash = info_hash
        .ok_or_else(|| AppError::bad_request("Magnet link sem infoHash válido (urn:btih)"))?;

    Ok(ParsedMagnet {
        raw: trimmed.to_owned(),
        info_hash,
        display_name,
        exact_length,
        trackers,
    })
}

fn normalize_btih(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() == 40 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(trimmed.to_ascii_lowercase());
    }
    if trimmed.len() == 32 {
        let decoded = decode_base32(trimmed)?;
        if decoded.len() == 20 {
            return Some(hex::encode(decoded));
        }
    }
    None
}

fn decode_base32(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() * 5) / 8);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;

    for ch in input.bytes() {
        let val: u32 = match ch.to_ascii_uppercase() {
            b'A'..=b'Z' => u32::from(ch.to_ascii_uppercase() - b'A'),
            b'2'..=b'7' => u32::from(ch - b'2') + 26,
            _ => return None,
        };
        buffer = (buffer << 5) | val;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            #[allow(clippy::cast_possible_truncation)]
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(h), Some(l)) = (from_hex(bytes[i + 1]), from_hex(bytes[i + 2])) {
                    out.push((h << 4) | l);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn from_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Rejects path traversal, absolute paths, drive letters, and null bytes in torrent file paths.
pub fn safe_torrent_path(path: &str) -> bool {
    if path.is_empty() || path.contains('\0') || path.starts_with('/') || path.starts_with('\\') {
        return false;
    }
    if path.len() >= 2 && path.as_bytes()[1] == b':' {
        return false;
    }
    !path
        .split(['/', '\\'])
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
}

#[derive(Debug, Clone)]
pub struct TorrentMetadataFile {
    pub name: String,
    pub path: String,
    pub length: u64,
    pub offset: u64,
}

pub fn validate_torrent_metadata(
    expected_hash: &str,
    actual_hash: &str,
    total_length: u64,
    piece_length: usize,
    piece_count: usize,
    files: &[TorrentMetadataFile],
    cache_bytes: usize,
) -> AppResult<()> {
    if !actual_hash.eq_ignore_ascii_case(expected_hash) {
        return Err(AppError::unprocessable(
            "Info hash dos metadados diverge do Magnet Link",
        ));
    }
    if files.is_empty() {
        return Err(AppError::unprocessable(
            "Metadados do torrent não contêm arquivos",
        ));
    }
    if files.len() > TORRENT_MAX_FILES {
        return Err(AppError::unprocessable(format!(
            "Torrent excede o limite de {TORRENT_MAX_FILES} arquivos"
        )));
    }
    if piece_count == 0 || piece_count > TORRENT_MAX_PIECES {
        return Err(AppError::unprocessable(
            "Quantidade de pieces inválida nos metadados do torrent",
        ));
    }
    let max_piece = cache_bytes.min(TORRENT_MAX_PIECE_BYTES);
    if piece_length < 16_384 || piece_length > max_piece {
        return Err(AppError::unprocessable(
            "Tamanho de piece fora do limite suportado",
        ));
    }
    if total_length == 0 {
        return Err(AppError::unprocessable(
            "Tamanho total inválido nos metadados do torrent",
        ));
    }
    for file in files {
        if !safe_torrent_path(&file.path) {
            return Err(AppError::unprocessable(
                "Caminho de arquivo inseguro detectado nos metadados do torrent",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_base32_and_trackerless_magnets() {
        let hex_mag = parse_magnet(
            "magnet:?xt=urn:btih:0123456789ABCDEF0123456789abcdef01234567&dn=Big+Buck+Bunny&xl=1048576",
        )
        .expect("hex magnet");
        assert_eq!(
            hex_mag.info_hash,
            "0123456789abcdef0123456789abcdef01234567"
        );
        assert_eq!(hex_mag.display_name.as_deref(), Some("Big Buck Bunny"));
        assert_eq!(hex_mag.exact_length, Some(1_048_576));
        assert_eq!(hex_mag.trackers.len(), 0);

        // Base32 encoded 20-byte all-zero hash = 32 'A's
        let b32 = parse_magnet("magnet:?xt=urn:btih:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")
            .expect("base32 magnet");
        assert_eq!(b32.info_hash, "0000000000000000000000000000000000000000");

        assert!(parse_magnet("https://example.com/file.torrent").is_err());
        assert!(!safe_torrent_path("../etc/passwd"));
        assert!(!safe_torrent_path("/abs/path.mkv"));
        assert!(safe_torrent_path("Season 1/episode01.mkv"));
    }
}
