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
    /// Build a canonical v1 URI using the media library's encoding and hash format.
    /// The URI includes untrusted size hints and tracker URLs; keep it private.
    pub fn canonical_uri(&self) -> String {
        streamforge_rs::torrent::Magnet {
            hash: self.info_hash.clone(),
            name: self.display_name.clone(),
            exact_length: self.exact_length,
            trackers: self.trackers.clone(),
        }
        .canonical()
    }
}

/// Adapt the public media parser to the application's fields and HTTP error type.
/// Conflicting BTIH values, unsupported tracker protocols and excessive tracker
/// lists are rejected by `StreamForge` rather than accepted or silently discarded.
pub fn parse_magnet(raw: &str) -> AppResult<ParsedMagnet> {
    let parsed = streamforge_rs::torrent::Magnet::parse(raw)
        .map_err(|_| AppError::bad_request("Invalid or unsupported magnet URI"))?;
    Ok(ParsedMagnet {
        raw: raw.trim().to_owned(),
        info_hash: parsed.hash,
        display_name: parsed.name,
        exact_length: parsed.exact_length,
        trackers: parsed.trackers,
    })
}

/// Portable path validation is owned by the media infrastructure library.
pub use streamforge_rs::torrent::safe_path as safe_torrent_path;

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

    #[test]
    fn canonical_roundtrip_preserves_unicode_spaces_plus_size_and_trackers() {
        let raw = "  magnet:?xt=URN:BTIH:0123456789ABCDEF0123456789ABCDEF01234567&dn=Caf%C3%A9+%2B+legal+fixture&xl=12345&tr=https%3A%2F%2Ftracker.example.invalid%2Fannounce&tr=udp%3A%2F%2Ftracker.example.invalid%3A6969%2Fannounce  ";
        let parsed = parse_magnet(raw).unwrap();
        assert_eq!(parsed.raw, raw.trim());
        assert_eq!(parsed.info_hash, "0123456789abcdef0123456789abcdef01234567");
        assert_eq!(parsed.display_name.as_deref(), Some("Café + legal fixture"));
        assert_eq!(parsed.exact_length, Some(12345));
        assert_eq!(
            parsed.trackers,
            [
                "https://tracker.example.invalid/announce",
                "udp://tracker.example.invalid:6969/announce"
            ]
        );
        let canonical = parsed.canonical_uri();
        let roundtrip = parse_magnet(&canonical).unwrap();
        assert_eq!(roundtrip.info_hash, parsed.info_hash);
        assert_eq!(roundtrip.display_name, parsed.display_name);
        assert_eq!(roundtrip.exact_length, parsed.exact_length);
        assert_eq!(roundtrip.trackers, parsed.trackers);
        assert_eq!(roundtrip.canonical_uri(), canonical);
    }

    #[test]
    fn rejects_conflicting_hashes_unsupported_trackers_and_excessive_tracker_lists() {
        let base = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
        assert!(
            parse_magnet(&format!(
                "{base}&xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            ))
            .is_err()
        );
        for tracker in [
            "file%3A%2F%2F%2Ftmp%2Ftracker",
            "ftp%3A%2F%2Ftracker.example.invalid%2Fannounce",
        ] {
            assert!(parse_magnet(&format!("{base}&tr={tracker}")).is_err());
        }
        let trackers = "&tr=https%3A%2F%2Ftracker.example.invalid%2Fannounce";
        assert!(parse_magnet(&format!("{base}{}", trackers.repeat(33))).is_err());
        assert_eq!(
            parse_magnet(&format!("{base}{}", trackers.repeat(32)))
                .unwrap()
                .trackers
                .len(),
            32
        );
    }

    #[test]
    fn lowercase_base32_canonicalizes_and_invalid_size_hints_remain_optional() {
        let parsed = parse_magnet(
            "magnet:?xt=URN:BTIH:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa&xl=invalid&dn=+legal++fixture+",
        )
        .unwrap();
        assert_eq!(parsed.info_hash, "0000000000000000000000000000000000000000");
        assert_eq!(parsed.display_name.as_deref(), Some("legal  fixture"));
        assert_eq!(parsed.exact_length, None);
        assert_eq!(
            parse_magnet(&parsed.canonical_uri()).unwrap().info_hash,
            parsed.info_hash
        );
    }
}
