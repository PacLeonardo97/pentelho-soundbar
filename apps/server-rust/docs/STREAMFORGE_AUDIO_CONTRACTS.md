# Shared audio integration contracts and worktree boundaries

Updated2026-12-08. The independent voice worktree is owned by Antigravity on
feat/voice-triggers. This media migration does not modify that directory/branch,
merge branches, or implement Voice Triggers, Vosk, VAD, STT, TTS, recognition,
action dispatch, persistence, API or frontend features.

The public media inventory is maintained in StreamForge's
`docs/api/audio-consumer-contracts.md`. Current contracts:

- File/owned-bridge continuous decode uses `Ffmpeg::pcm_stream` or
  `pcm_stream_bridge`, with a caller-owned bounded sink and cancellation token.
- Mono16k signed16 little-endian PCM uses PcmStreamConfig channels1,
  sample_rate16000 and a bounded frame-aligned chunk size (640bytes is20ms).
  Sink write boundaries do not establish recognition windows or rendered timing.
- Opus encoding uses `opus_stream`, `opus_stream_bridge` or container-based
  `opus_stream_reader`, with a bounded caller mpsc sink and explicit channels,
  coded frame duration, bitrate, gain and thread budget.
- `ogg_opus::OggOpusReader` is compressed packet framing, not raw Opus decoding.
- Public raw-packet Opus decode and typed raw-PCM resampling/encoding input are
  missing capabilities, explicitly PENDING in the library completion roadmap.
  Do not introduce a permanent generic implementation in the application.
- Cancel and await owned operations for cleanup. Reuse one deliberately configured
  Ffmpeg pool; resource counters are ownership observations, not total RSS.

## TeamSpeak receive ownership and likely conflicts

The current `protocol/connection.rs::run_session_loop` owns the UDP receive loop,
decryption, transport generations and command acknowledgement. Its dispatch
handles commands/ACK/ping; no inbound voice event exists in `TsLiveEvent` today.
`OutgoingCmd::Voice` and `TsConnectionHandle::send_voice` are outbound APIs, not a
capture subscription. Adding incoming audio belongs to the voice/TeamSpeak work;
it must preserve this single receive owner rather than race another recv loop.

The existing events_tx is an unbounded control-event sender. Do not route PCM or
high-rate voice packets through it. A receive tap needs a separate bounded path,
explicit overflow/discontinuity reporting and a policy that never blocks protocol
ACKs/pings on recognition work. Authenticate/decrypt packets before extracting
media. Preserve per-source identity/order/codec metadata and reset generic codec
state on real discontinuities. Do not assume TeamSpeak packets are RTP packets.

Potential overlapping files are protocol/connection.rs, teamspeak/client.rs,
teamspeak/mod.rs, domain/audio/playback.rs, app state/composition, Cargo.toml and
Cargo.lock. The media migration currently changes P-256 identity adaptation and
security dependency versions, shared audio parser delegation and public library
adapters. Preserve those security updates during any later explicitly authorized
merge; this document does not authorize a merge or modify the other worktree.
The current migration does not add incoming voice dispatch or consume its events.

## Existing playback service boundary

`domain/audio/playback.rs::PlaybackManager` owns enqueue_sound/enqueue_music,
stop/skip/pause/resume/seek and volume, together with queue/history policies.
`AudioFrameClock` still performs current TeamSpeak packet scheduling. The Ogg
adapter now delegates compressed framing to StreamForge, while legacy live
process/scheduling migration remains debt. The library's WebRTC Controller is not
a replacement for application TeamSpeak routing. Feed generated audio through
existing playback services; application policy decides priority/preemption,
ducking, command authorization and exclusion of the bot's own capture.

Raw received Opus decoding must preserve independent stream state; raw PCM needs
an explicit input sample format/rate/channel contract. Neither capability should
be claimed available merely because file decoding and PCM output settings exist.
