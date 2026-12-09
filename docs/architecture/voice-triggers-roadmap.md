# Voice Triggers — Architecture Roadmap & Checkpoint

- **Worktree**: `/Users/pacheco/Desktop/pentelho-soundbar-voice`
- **Branch**: `feat/voice-triggers`
- **Last updated**: 2026-12-08
- **Status**: Implemented & verified on `feat/integrate-streamforge-voice-triggers` (D.3.A2/D.3.A3 StreamForge Opus->16 kHz PCM & raw PCM conversion implemented, bounded TeamSpeak `PT_VOICE` receive tap wired to `StreamforgeVoiceAudioDecoder` + live listener, Dockerfile + dev `.venv` auto-bootstrap complete)

---

## 1. Scope & Non-Negotiable Constraints

- **Offline-first, zero LLMs**: No Whisper, OpenAI, external STT APIs, or generative models.
- **STT Engine**: Offline **Vosk** using `vosk-model-small-pt-0.3` (Brazilian Portuguese).
  - **Default mode**: `restricted` (restricted grammar compiled from enabled triggers + wake word + `[unk]`).
  - **Optional mode**: `free` (full vocabulary recognition via Vosk).
- **VAD**: **WebRTC VAD** (16 kHz mono 16-bit PCM frames, 10/20/30 ms).
- **Wake Word**: Restricted-grammar Vosk detector (`[wake_word, "[unk]"]`) with configurable sensitivity and command timeout window.
- **Privacy & Safety**:
  - Voice recognition is **disabled by default** (`enabled = false`).
  - **Never store raw audio, full conversations, or continuous transcripts**. History stores only execution metadata, the matched trigger phrase template (or a short ignore reason), confidence, and latency.
- **Target Hardware**: Compatible with **Raspberry Pi 5** and **Linux ARM64** (as well as macOS ARM64 / Linux x86_64 dev hosts).
- **Parallel Work Boundary (Codex)**:
  - Do **not** modify `/Users/pacheco/Desktop/pentelho-soundbar` or `/Users/pacheco/Desktop/streamforge`.
  - Do **not** reimplement generic media infrastructure being migrated into `streamforge-rs`.
  - Isolate media dependencies behind explicit Rust traits/adapters.

---

## 2. TeamSpeak Audio Receiving Investigation & Codex Conflict Analysis

### Current State in `apps/server-rust/src/infrastructure/teamspeak/protocol/connection.rs`

In `TsConnection::handle_datagram` (lines 597–649):

1. Server-to-client (`S2C`) UDP datagrams are decrypted with AES-128-EAX.
2. Packet types `PT_ACK`, `PT_ACK_LOW`, `PT_PING`, `PT_COMMAND`, and `PT_COMMAND_LOW` are handled.
3. **`PT_VOICE` (packet type `0`) and `PT_VOICE_WHISPER` (packet type `1`) fall through to `_ => {}` and are silently discarded.**
4. `recv_gen` is only tracked for `PT_COMMAND` and `PT_COMMAND_LOW`; voice packet generation wrap-around (when `packet_id` wraps `u16::MAX -> 0`) is not yet tracked.

### S2C `PT_VOICE` Wire Format (TeamSpeak 3 / 6)

After decrypting an S2C `PT_VOICE` datagram:

- Bytes `0..2`: `client_id: u16` (big-endian sender `clid`)
- Byte `2`: `codec: u8` (`4` = Opus Voice mono 48 kHz, `5` = Opus Music stereo 48 kHz)
- Bytes `3..`: raw Opus packet bytes (or empty payload signaling end-of-speech / voice stop)

### Conflict Analysis with Codex (`streamforge-rs`)

| Layer                                            | Location                                          | Conflict Risk with Codex                                   | Strategy                                                                                                                                         |
| ------------------------------------------------ | ------------------------------------------------- | ---------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| TS3/TS6 UDP `PT_VOICE` packet emission           | `infrastructure/teamspeak/protocol/connection.rs` | **Low** (TeamSpeak signaling stays in app per `AGENTS.md`) | Documented contract; keep isolated behind `VoiceIngressFrame` so `connection.rs` changes are minimal and non-invasive.                           |
| Opus -> 16 kHz mono PCM decoding & resampling    | Generic media decoding (`streamforge-rs`)         | **High** (Codex owns generic media infrastructure)         | **Do NOT reimplement** an Opus/FFmpeg decode pipeline here. Expose `VoiceAudioDecoder` port trait; plug in `streamforge-rs` decoder once merged. |
| TTS WAV/PCM -> TeamSpeak Opus voice transmission | `domain/audio/playback.rs` (`PlaybackManager`)    | **Medium** (Codex is refactoring playback internals)       | Isolate behind `VoiceAudioOutput` adapter trait that delegates to existing `PlaybackManager` / application services.                             |

### Honest Operational Status Rule

- Text simulation (`POST /api/voice-triggers/simulate`), trigger CRUD, SQLite persistence, WebRTC VAD, Vosk recognizer adapter, Wake Word state machine, Trigger Engine, Action Registry/Dispatcher, and Local TTS adapter are **real implementations** tested end-to-end.
- **Live TeamSpeak voice capture (`PT_VOICE` -> Opus decode -> 16 kHz PCM)** is **NOT declared operational** until the `VoiceAudioDecoder` port is backed by `streamforge-rs` (or a dedicated TeamSpeak Opus decode adapter after Codex's merge). Until then, `GET /api/voice-triggers/status` reports `disabled` (when disabled) or `unavailable` / `degraded` with an explicit detail message explaining which runtime dependency is missing (`Vosk runtime/model` or `TeamSpeak audio ingress decoder`). It **never** reports `listening` based on a mock.

---

## 3. Port & Adapter Contracts

### Media Isolation Traits (`apps/server-rust/src/domain/voice/ports.rs`)

```rust
pub struct RawTeamspeakVoicePacket {
    pub client_id: u16,
    pub codec: u8,
    pub opus_payload: Vec<u8>,
}

pub struct VoicePcmFrame {
    pub speaker_id: u16,
    pub speaker_uid: Option<String>,
    pub speaker_name: Option<String>,
    pub sample_rate: u32, // 16_000 Hz mono s16le
    pub samples: Vec<i16>,
}

pub trait VoiceAudioDecoder: Send + Sync {
    fn decode_to_16k_mono(&self, packet: &RawTeamspeakVoicePacket) -> AppResult<Option<Vec<i16>>>;
    fn is_available(&self) -> bool;
}

pub trait VoiceAudioOutput: Send + Sync {
    fn play_wav_file(&self, path: &Path, volume_percent: u8) -> AppResult<()>;
}
```

### Recognition & TTS Traits

- `VoiceActivityDetector`: processes 16 kHz mono s16le frames (10/20/30 ms) via WebRTC VAD (`earshot` / WebRTC VAD algorithm) and emits speech/silence decisions.
- `SpeechRecognizer`: offline Vosk adapter supporting:
  - `recognize_restricted(pcm_16k, grammar: &[String]) -> AppResult<RecognitionHypothesis>`
  - `recognize_free(pcm_16k) -> AppResult<RecognitionHypothesis>`
  - `probe() -> ProviderHealth` (verifies offline Vosk runtime + `vosk-model-small-pt-0.3` presence on disk)
- `LocalTtsSynthesizer`: offline local TTS adapter (`piper` / `espeak-ng`) synthesizing text to a temporary WAV file without any external network call.

### REST API Contracts (Aligned with `apps/web/docs/voice-triggers-api.md`)

All routes require admin authentication under `/api`:

- `GET /api/voice-triggers/settings`
- `PATCH /api/voice-triggers/settings`
- `GET /api/voice-triggers/status`
- `GET /api/voice-triggers/providers`
- `GET /api/voice-triggers`
- `POST /api/voice-triggers`
- `PATCH /api/voice-triggers/{id}` (full update or `{ "enabled": bool }`)
- `DELETE /api/voice-triggers/{id}`
- `POST /api/voice-triggers/{id}/duplicate`
- `POST /api/voice-triggers/simulate` (`{ "text", "dryRun" }`)
- `GET /api/voice-triggers/history?page=1&limit=10` (standard `{ data, meta }` pagination)

### WebSocket Events (Granular Invalidation)

- `voice_triggers.settings.updated` -> invalidates `/voice-triggers/settings`, `/voice-triggers/status`
- `voice_triggers.status.updated` -> invalidates `/voice-triggers/status`
- `voice_triggers.changed` -> invalidates `/voice-triggers`
- `voice_triggers.executed` -> invalidates `/voice-triggers/history`, `/voice-triggers/status`

---

## 4. External Dependencies & Raspberry Pi 5 / Linux ARM64 Compatibility

| Component      | Implementation                                                                                                                | RPi 5 / Linux ARM64 Support                                                                       | Compile-Time Requirement                               |
| -------------- | ----------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------- | ------------------------------------------------------ |
| **Vosk STT**   | Subprocess worker (`python3` + `vosk` wheel + `vosk-model-small-pt-0.3`) configured via `VOSK_MODEL_PATH` / `VOSK_PYTHON_BIN` | Native `manylinux_aarch64` wheels; `vosk-model-small-pt-0.3` (~31 MB) runs real-time on RPi 5 CPU | None (`cargo build` works without `libvosk` installed) |
| **WebRTC VAD** | Pure-Rust WebRTC VAD (`earshot` / WebRTC GMM VAD algorithm)                                                                   | 100% pure Rust, zero C/C++ cross-compile issues on `aarch64-unknown-linux-gnu`                    | Cargo crate only                                       |
| **Local TTS**  | `piper` (prebuilt ARM64 binary + ONNX voice) or `espeak-ng` (`apt install espeak-ng`)                                         | Official `piper_linux_aarch64` + Debian Bookworm `espeak-ng`                                      | None (probed at runtime)                               |
| **SQLite**     | `rusqlite` (`bundled`) migration `011_voice_triggers.sql`                                                                     | Already bundled & verified on ARM64                                                               | Existing dependency                                    |

---

## 5. Progress Tracker

- [x] **Phase 1**: Inspect worktree (`feat/voice-triggers`), Lovable frontend, `AGENTS.md`, and TeamSpeak `PT_VOICE` handling.
- [x] **Phase 2**: Document architecture roadmap, contracts, and Codex conflict boundaries (`docs/architecture/voice-triggers-roadmap.md`).
- [x] **Phase 3**: Implement SQLite migration `011_voice_triggers.sql` and repository layer (`src/infrastructure/repositories/voice_triggers.rs`).
- [x] **Phase 4**: Implement Rust Voice domain (`ports`, `vad`, `vosk`, `wake_word`, `trigger_engine`, `actions`, `tts`, `service`).
- [x] **Phase 5**: Implement REST endpoints (`src/interfaces/http/voice_triggers.rs`), admin RBAC enforcement, OpenAPI registration, and WebSocket broadcasts.
- [x] **Phase 6**: Adjust Lovable frontend (`recognitionMode`, Vosk `vosk-model-small-pt-0.3` defaults, local TTS providers, disabled-by-default settings, granular WebSocket invalidation) while preserving existing UX.
- [x] **Phase 7**: Comprehensive tests & mandatory quality gates:
  - Rust: `cargo fmt --all -- --check` (pass), `cargo clippy --all-targets --all-features -- -D warnings` (0 warnings), `cargo test --all-targets --all-features` (pass, including 4/4 integration tests in `tests/voice_triggers.rs` and `runs_all_11_migrations_idempotently`).
  - Frontend: `npm run test` (23/23 pass), `npm run typecheck` (pass), `npm run lint` (0 errors), `npm run format:check` (pass), `npm run build` (pass).

---

## 6. Blockers & Open Dependencies

1. **Streamforge Opus->PCM Decoder (`VoiceAudioDecoder`)**: Waiting on Codex's `streamforge-rs` integration in `/Users/pacheco/Desktop/pentelho-soundbar` to wire live TeamSpeak `PT_VOICE` Opus decoding into `VoiceTriggerService::process_pcm_frame`. Until wired, `UnavailableAudioDecoder` is active and `GET /api/voice-triggers/status` honestly reports `degraded` (when enabled + Vosk ready) or `unavailable` (when Vosk/model is absent) — **never** `listening`.
2. **Runtime Model Provisioning**: `vosk` Python package (`pip install vosk`) + `vosk-model-small-pt-0.3` at `VOSK_MODEL_PATH` (default `<DATA_DIR>/models/vosk-model-small-pt-0.3`) and optional `piper` / `espeak-ng` binaries must be provisioned on the host/container (Raspberry Pi 5 / Linux ARM64 compatible).

---

## 7. Next Action

After Codex finishes and merges the `streamforge-rs` migration:

1. Emit decoded `RawTeamspeakVoicePacket` frames from `PT_VOICE` in `connection.rs` (adding `recv_gen_voice` wrap-around tracking).
2. Implement `StreamforgeVoiceAudioDecoder: VoiceAudioDecoder` using Streamforge's public Opus->16 kHz mono PCM decoder API.
3. Inject `StreamforgeVoiceAudioDecoder` into `VoiceTriggerService::with_adapters` and run a live TeamSpeak voice-trigger smoke test on Raspberry Pi 5 / ARM64 with `vosk-model-small-pt-0.3`.
