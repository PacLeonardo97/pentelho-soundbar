//! Symptom: the consumer path validator accepted Windows alternate data streams.
//! Expected: torrent paths use Streamforge's portable containment policy.
//! Reproduction: no filesystem or network is required; `movie.mkv:payload` is
//! accepted by the old consumer validator and rejected by the library contract.
use soundbot_server::domain::torrent::magnet::safe_torrent_path;

#[test]
fn rejects_alternate_streams_and_preserves_safe_relative_paths() {
    for invalid in [
        "movie.mkv:payload",
        "folder/name:stream",
        "../clip",
        "C:\\clip",
        "/clip",
    ] {
        assert!(!safe_torrent_path(invalid), "accepted {invalid}");
    }
    for valid in ["movie.mkv", "Season 1/episode 2.mkv", "folder\\clip.webm"] {
        assert!(safe_torrent_path(valid), "rejected {valid}");
    }
}
