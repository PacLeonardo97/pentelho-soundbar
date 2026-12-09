"""Positive and negative fixtures for the architecture guard, without external I/O."""
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "media_boundaries", Path(__file__).parents[1] / "check-media-boundaries.py"
)
guard = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(guard)


class MediaBoundaries(unittest.TestCase):
    def rules(self, source, path="src/domain/media.rs"):
        return guard.inspect_source(source, path)[0]

    def test_public_library_imports_and_aliases_are_allowed(self):
        self.assertEqual(self.rules("use streamforge_rs::{webrtc::{Config, Publisher}, rtp::Packet};"), set())
        self.assertEqual(self.rules("use streamforge_rs::webrtc as media; fn f() { media::Publisher::new(c); }"), set())
        self.assertEqual(self.rules("fn f() { streamforge_rs::webrtc::Publisher::new(c); }"), set())

    def test_direct_and_aliased_backends_are_rejected(self):
        for source in ["use webrtc::PeerConnection as Peer;", "use rtc::{rtp::Packet};", "fn f() { librqbit::Session::new(p); }"]:
            self.assertIn("backend-api", self.rules(source))

    def test_literals_comments_and_test_modules_do_not_trigger(self):
        source = '''// Command::new("ffmpeg")
/* outer /* use webrtc::Peer; */ comment */
fn text() { let s = r##"use librqbit::Session;"##; }
#[cfg(test)] mod tests { fn fixture() { Command::new("ffmpeg"); } }
'''
        self.assertEqual(self.rules(source), set())

    def test_renamed_and_dynamic_process_construction_is_rejected(self):
        for source in [
            'use tokio::process::Command as Process; fn f() { Process::new("ffmpeg"); }',
            'fn f() { std::process::Command::new("ffprobe"); }',
            'fn f() { Command::new(program); }',
        ]:
            self.assertIn("media-process", self.rules(source))
        self.assertEqual(self.rules('fn f() { Command::new("yt-dlp"); }'), set())

    def test_range_servers_and_parallel_media_sockets_are_rejected(self):
        self.assertIn("range-server", self.rules('fn f() { headers.insert(CONTENT_RANGE, value); }'))
        self.assertIn("media-socket", self.rules('use tokio::net::UdpSocket as Media; fn f() { Media::bind(addr); }'))
        self.assertEqual(self.rules('fn f() { UdpSocket::bind(addr); }', "src/infrastructure/teamspeak/protocol/connection.rs"), set())

    def test_fixed_rtp_writes_and_legacy_fallback_are_rejected(self):
        self.assertIn("rtp-rewrite", self.rules('fn f() { output[2..4].copy_from_slice(&seq.to_be_bytes()); }'))
        self.assertIn("legacy-mechanism", self.rules('fn legacy_media_fallback() {}'))

    def test_migrated_ogg_framing_cannot_return_to_production_audio(self):
        path = "src/domain/audio/ogg_opus.rs"
        for marker in ['b"OggS"', 'b"OpusHead"', 'b"OpusTags"']:
            self.assertIn("ogg-framing", self.rules(f"fn parse() {{ consume({marker}); }}", path))
        self.assertEqual(self.rules(
            '#[cfg(test)] mod tests { fn fixture() { consume(b"OggS"); } }', path
        ), set())
        self.assertEqual(self.rules(
            'use streamforge_rs::ffmpeg::ogg_opus::OggOpusReader; fn read() {}', path
        ), set())

    def test_dependency_aliases_and_target_tables_cannot_bypass_ownership(self):
        manifest = {"dependencies": {"streamforge-rs": {"version": "=0.2.0", "default-features": False}, "peer": {"package": "webrtc", "version": "0.21"}}}
        self.assertTrue(guard.manifest_errors(manifest, {}))
        manifest["dependencies"].pop("peer")
        manifest["target"] = {"cfg(unix)": {"dependencies": {"rtc": "0.21"}}}
        self.assertTrue(guard.manifest_errors(manifest, {}))

    def test_production_fingerprints_ignore_comments_and_tests_but_not_new_code(self):
        original = "fn f() { call(); }"
        decorated = original + " // comment\n#[cfg(test)] mod tests { fn fixture() {} }"
        self.assertEqual(guard.inspect_source(original, "x")[1], guard.inspect_source(decorated, "x")[1])
        self.assertNotEqual(guard.inspect_source(original, "x")[1], guard.inspect_source(original + " fn g() {}", "x")[1])

    def test_repository_check_rejects_new_implementations_changed_debt_and_orphans(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            backend = root / "apps/server-rust"
            (backend / "src").mkdir(parents=True)
            (backend / "tests/regression").mkdir(parents=True)
            (root / "scripts").mkdir()
            (backend / "Cargo.toml").write_text('''[dependencies]
streamforge-rs = { version = "=0.2.0", default-features = false }
[[test]]
name = "regression"
path = "tests/regression/mod.rs"
''')
            (backend / "tests/regression/mod.rs").write_text("")
            debt_file = root / "scripts/media-migration-debt.json"
            debt_file.write_text('{"sources": {}, "dependencies": {}}')
            source = backend / "src/lib.rs"
            source.write_text("pub fn business_rule() {}")
            self.assertEqual(guard.check(root), [])
            source.write_text("use webrtc as renamed; fn f() {}")
            self.assertTrue(guard.check(root))
            rules, digest = guard.inspect_source(source.read_text(), "src/lib.rs")
            debt_file.write_text(json.dumps({"sources": {"src/lib.rs": {
                "rules": sorted(rules), "sha256": digest,
                "reason": "Fixture for an existing capability gap", "remove_when": "Migrated",
            }}, "dependencies": {}}))
            self.assertEqual(guard.check(root), [])
            source.write_text(source.read_text() + " fn another_engine() {}")
            self.assertTrue(any("frozen" in e for e in guard.check(root)))
            (backend / "tests/regression/orphan.rs").write_text("#[test] fn undiscovered() {}")
            self.assertTrue(any("discovery" in e for e in guard.check(root)))
            (backend / "tests/regression/mod.rs").write_text('#[path = "orphan.rs"] mod orphan;')
            (backend / "tests/regression/orphan.rs").write_text("#[ignore] #[test] fn ignored() {}")
            self.assertTrue(any("ignored permanent" in e for e in guard.check(root)))
            (backend / "tests/regression/orphan.rs").write_text("fn accidentally_not_a_test() {}")
            self.assertTrue(any("contains no test" in e for e in guard.check(root)))


if __name__ == "__main__":
    unittest.main()
