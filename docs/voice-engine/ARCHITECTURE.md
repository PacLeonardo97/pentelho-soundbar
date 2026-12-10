# SoundBot — Voice Engine Modular Architecture

## 1. Overview & Layer Boundaries

The Voice Engine follows a modular monolith architecture with strict dependency inversion:

- **Pure Domain (`apps/server-rust/src/domain/voice/engine/`)**:
  - `contracts.rs`: `AudioFormat`, `AudioFrame`, `AudioSource`, `ProviderCategory`, `ProviderLifecycleState`, `ProviderCapabilities`, `ProviderHealth`, `VoiceError`, `ActivationPolicy`, `ModelManifest`, and traits (`AudioInputPort`, `AudioOutputPort`, `VadProvider`, `WakeWordDetector`, `SttProvider`, `TtsProvider`).
  - `registry.rs`: `VoiceProviderRegistry` tracking lifecycle state independently from registration (`Registered`, `Configured`, `Initialized`, `Operational`, `Unavailable`, `Recovering`, `Failed`).
  - `session.rs`: `VoiceSessionOrchestrator` explicit state machine with per-user/origin isolation, stale-audio rejection, and single-command enforcement.
  - `model_manager.rs`: `ModelManager` with safe model switching + rollback, active-model deletion protection, and disk accounting.
  - `supervisor.rs`: `WorkerSupervisor` with POSIX signal classification (`SIGILL`/`SIGSEGV`/`SIGABRT`/`SIGKILL`), exponential backoff, and circuit breaker.
  - `cache.rs`: `BoundedTtsCache` with SHA-256 cache keys (no raw text in keys/filenames) and entry/byte limits.
  - `audio_convert.rs`: Pure-Rust PCM resampler & WAV validator (8–96 kHz mono/stereo -> canonical 16 kHz mono PCM, 10 MiB / 30 s cap).
  - **Enforced Boundary**: Automated test `stage1_domain_engine_has_zero_direct_infrastructure_dependencies` guarantees zero direct imports of `teamspeak`, `axum`, `rusqlite`, `whisper_rs`, `earshot`, or `Command`.

## 2. End-to-End Voice Flow

```mermaid
flowchart LR
    TS["TeamSpeak / Browser / WAV Upload"] --> CONV["Canonical 16 kHz Mono PCM (AudioFrame + captured_at)"]
    CONV --> VAD["VadProvider (Earshot 2.x Neural VAD)"]
    VAD --> KWS["WakeWordDetector (Vosk Restricted KWS)"]
    KWS -->|"Wake Detected"| SESS["VoiceSessionOrchestrator"]
    SESS -->|"Acknowledging"| ACK["Local TTS ('Como posso ajudar?')"]
    ACK -->|"Playback Finished"| LISTEN["ListeningCommand (rejects captured_at < opened_at)"]
    LISTEN --> STT["SttProvider (Whisper.cpp / Vosk)"]
    STT --> TRIG["Trigger Engine + Action Dispatcher"]
    TRIG --> CONF["Pre-Action TTS Confirmation (BoundedTtsCache)"]
    CONF --> ACT["Execute Action (Music / Video / Sound / Bot)"]
```

## 3. Adding a New Provider (VAD / KWS / STT / TTS)

1. Implement the pure-domain trait (`VadProvider`, `WakeWordDetector`, `SttProvider`, or `TtsProvider`) in an adapter module outside `domain/voice/engine/`.
2. Return honest `ProviderHealth` — never report `Operational` unless the native runtime and required model files have been validated.
3. For remote/commercial providers:
   - Set `commercial_opt_in: true`, `offline: false`.
   - Keep **disabled by default**.
   - Validate endpoint URLs with `validate_remote_tts_endpoint` (HTTPS + SSRF blocklist).
   - Redact credentials (`[REDACTED]`) in `Debug` and logs.
4. Register the provider in `VoiceProviderRegistry` inside `VoiceTriggerService::with_whisper_and_adapters`.
5. Add unit & regression tests in `apps/server-rust/tests/voice_triggers/engine_core.rs`.

## 4. Recommended Raspberry Pi 5 (16 GB RAM, ARM64) Configuration

| Component | Recommended Setting                                                       | Notes                                                                       |
| --------- | ------------------------------------------------------------------------- | --------------------------------------------------------------------------- |
| VAD       | `earshot`                                                                 | Quantized 8-bit RNN, NEON SIMD, 0.29s per 30s audio                         |
| KWS       | `vosk_kws` (`activationPolicy = "isolated"`)                              | Rejects unknown confidence & casual mid-sentence matches                    |
| STT       | `whisper` (`ggml-base-q5_1.bin`, `whisperThreads = 2`, `language = "pt"`) | Build with `GGML_NATIVE=OFF` and `GGML_CPU_ARM_ARCH=armv8.2-a+dotprod+fp16` |
| TTS       | `piper` (`pt-BR-razo-medium`)                                             | SHA-256 bounded cache + optional `espeak-ng` fallback                       |
| Sessions  | `maxConcurrentSessions = 4`                                               | Per-user/origin isolation with automatic timeout sweep                      |
