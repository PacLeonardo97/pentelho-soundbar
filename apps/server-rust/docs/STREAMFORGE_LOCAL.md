# Local StreamForge integration and validation

> Historical validation record from 2026-12-04. Current Cargo integration uses
> published `=0.1.0`, not the sibling path shown below. Current APIs, security
> results, remaining gaps and checks are tracked in [the ownership audit](MEDIA_INFRASTRUCTURE_AUDIT.md).
> These historical results must not be presented as results of the current refactor.

Date: 2026-12-04. This is a native macOS consumer validation, not production certification or permission to publish/deploy.

## Repository baseline and scope

Both existing repositories stayed in place. StreamForge started clean at `d5dabd6ea182faaffd5d26249a41acf810f269dc`. SoundBot started at `591f292aff7c25226b97ec3ce36df8184a518444` with an existing modification to `.github/workflows/ci.yml`. No workflow was edited during integration. Existing changes and later staged library changes were preserved; nothing was committed, pushed, tagged, deployed or published.

Cargo.toml uses the requested local dependency:

```toml
streamforge-rs = { path = "../../../streamforge", features = ["full"] }
```

`cargo metadata --format-version 1 --locked` confirmed `/Users/pacheco/Desktop/streamforge/Cargo.toml`, package `streamforge-rs` 0.1.0. No remote Git or registry substitution is used for this library. SoundBot's direct WebRTC dependency moves from 0.14 to exactly 0.17.3 to share the private library backend. Compatible Tokio/Rustls/librqbit dependencies resolve without incompatible patches or security exceptions. SoundBot remains UNLICENSED; StreamForge original code remains MIT. No original SoundBot implementation was copied into the MIT library.

## Compatibility matrix after integration

| Capability            | Classification                       | Implemented boundary / remaining gap                                                                                                                                     |
| --------------------- | ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| FFmpeg / FFprobe      | Partially compatible                 | Local-file probes and owned progressive bridges use bounded library processes; arbitrary URL/yt-dlp pipe process ownership remains in SoundBot                           |
| Audio processing      | Partially compatible                 | Real PCM, Opus RTP, gain and transcoding tested; the existing continuous Ogg/PCM queue pipeline remains active                                                           |
| Video processing      | Partially compatible                 | Probing, JPEG thumbnail encoding, VP8/H264 transforms and RTP available; live segment/control orchestration stays in SoundBot                                            |
| RTP                   | Fully compatible for tested pipeline | Library continuity preserves sequence, timestamps, SSRC and VP8 PictureID; adapter retains SoundBot's initial clock offset                                               |
| WebRTC                | Partially compatible                 | Native DTLS and real A/V delivery to two viewers pass; configurable audio-first/sendonly SDP and stream ID work; real TeamSpeak 6 interoperability is pending            |
| BitTorrent            | Partially compatible                 | Library engine resolves generated trackerless magnets from explicit local peers; SoundBot retains its secure discovery, file/cache policy and registry                   |
| HTTP Range            | Fully compatible for tested sources  | Actual SoundBot ManagedTorrent readers feed the library's bounded bridge; GET/HEAD/206/416, suffix ranges, concurrent readers and cleanup tested                         |
| DHT                   | Partially compatible                 | Discovery exists in the library; SQLite persistence and SoundBot's stronger dynamic peer/SSRF policy are not replaced                                                    |
| Playback lifecycle    | Partially compatible                 | Existing real SoundBot pause/resume/seek/stop/volume tests pass with the library publisher/continuity; no generic continuous player replacement is claimed               |
| Cancellation          | Partially compatible                 | Library tokens, timeouts and joined cleanup tested; HTTP request abandonment still relies on future drop for some adapter operations                                     |
| Resource management   | Partially compatible                 | Bounded process pools, viewer queues and Range connections; logical RAM admission/release tested; no universal RSS/disk quota or long-running application registry bound |
| Telemetry             | Partially compatible                 | Library logical/downloaded/playable counters remain distinct; SoundBot swarm/frontend telemetry mapping remains application-owned                                        |
| Hardware acceleration | Missing in library replacement       | Library software output is tested; existing validated SoundBot hardware policy remains active and is not replaced by compiled accelerator inventory                      |

The missing generic extensions required for safe implemented replacements were added to StreamForge: JPEG thumbnails, typed probing of an owned loopback bridge, configurable WebRTC stream ID/order, send-only tracks and reusable viewer disconnect. A new timestamped regression fixes oversized async media futures exposed by consumer Clippy.

A complete extraction of continuous process controls, progressive whole-movie cache policy, persistent DHT and validated hardware fallback is not demonstrated. Replacing those working components now would violate the requirement to preserve functionality and security. The application still owns TeamSpeak protocol/signaling, REST/WS contracts, authentication, SQLite, queue, business policy and hardware preferences. No silent backend substitution was added.

## Implemented paths and compatibility details

- `infrastructure/audio_probe.rs` and `video_probe.rs` translate library metadata into existing application contracts. Audio format/duration validation remains in SoundBot. Shared media process pools enforce two subprocesses per audio/video pool, original 15/20-second deadlines and bounded 262,144-byte stdout captures. Very large metadata can now fail explicitly at the limit rather than accumulating unbounded output.
- JPEG thumbnails are encoded in memory by the library. SoundBot retains ownership of its thumbnail paths and existing regeneration policy.
- `VideoRtpContinuity` delegates active-track continuity to the library and preserves the initial SoundBot frame offset. Malformed packets are logged and rejected before publication.
- `WebRtcPublisher` delegates media transport, admission, bounded queues, RTCP draining and peer cleanup to StreamForge. The application keeps SDP/ICE transport and sends staged candidate notifications only after delivering the offer. Replacing a viewer ID closes the previous connection before creating its replacement; failed renegotiation requires explicit recovery. Full ICE gathering can change offer latency compared with the old brief gathering wait. Real TeamSpeak validation is required for these differences.
- The actual selected `ManagedTorrent::stream` implements RangeSource. The library bridge owns HTTP parsing and bounded requests. Application stop awaits bridge shutdown; dropping the stream requests cleanup through its stop flag. SoundBot secure discovery, SQLite and telemetry remain unchanged.
- No existing test assertion was weakened. Seven existing live-only tests remain ignored by their original declarations; they require external TeamSpeak, YouTube or public swarms. They were not enabled, copied into new fixtures or represented as passing.

## Automated validation

Host: Apple M2 Pro, macOS ARM64; Rust 1.100.1; FFmpeg/FFprobe 9.1. Local socket tests ran outside the restricted execution sandbox. No Linux/Windows native or real hardware-acceleration claim is made.

| Check                                                                                  | Actual outcome                                                                                                                                           |
| -------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| SoundBot `cargo fmt --all -- --check`                                                  | Passed                                                                                                                                                   |
| SoundBot `cargo check --all-targets --all-features --locked`                           | Passed                                                                                                                                                   |
| SoundBot `cargo clippy --all-targets --all-features --locked -- -D warnings`           | Passed                                                                                                                                                   |
| SoundBot `cargo test --all-targets --all-features --locked`                            | 93 passed; 7 existing opt-in live tests ignored                                                                                                          |
| SoundBot `cargo build --release --locked`                                              | Passed; local build only                                                                                                                                 |
| StreamForge format, all-target/all-feature check and strict Clippy                     | Passed                                                                                                                                                   |
| StreamForge `cargo test --all-targets --all-features --locked`                         | 46 passed, including deterministic E2E and fuzz smoke; examples/benchmark target retained                                                                |
| StreamForge doctests and rustdoc with `RUSTDOCFLAGS="-D warnings"`                     | 1 doctest passed; documentation passed                                                                                                                   |
| `python3 scripts/check-regressions.py` in StreamForge                                  | Verified/executed 16 tests in 7 files                                                                                                                    |
| `bash scripts/feature-matrix.sh` in StreamForge                                        | Passed default/no-default/individual/full tests and all 32 feature-subset checks with dependency isolation                                               |
| `cargo audit` in StreamForge                                                           | Failed: 2 unchanged upstream vulnerabilities                                                                                                             |
| `cargo deny --all-features check` in StreamForge                                       | Failed on the same 2 advisories; no license/source/ban errors; duplicate/license warnings remain                                                         |
| `python3 scripts/check-package.py --allow-dirty` in StreamForge                        | Passed self-contained archive and extracted-target verification                                                                                          |
| `cargo publish --dry-run --all-features --locked --allow-dirty` in StreamForge         | Passed; Cargo explicitly aborted upload because this was a dry run                                                                                       |
| SoundBot `cargo audit`                                                                 | Failed: 10 findings in existing vulnerable dependency versions                                                                                           |
| SoundBot root `npm run format:check`, `npm run typecheck`, `npm test`, `npm run build` | Passed; 16 frontend tests passed                                                                                                                         |
| SoundBot root `npm run lint`                                                           | Failed on existing frontend findings: music import order error, app console warning and MediaHistory fast-refresh warning; frontend code was not changed |
| `docker compose ... config --quiet`                                                    | Passed for the private Compose configuration                                                                                                             |
| Docker build/runtime                                                                   | Not executed: Docker daemon absent; permission to start Desktop was requested and not assumed                                                            |

The complete private validation command ran all gates despite earlier failures and returned failure for the security/lint blockers. Separate final Rust validation also covered the newly added actual-reader test. Red reproduction of the library future-state bug reported `probe retains 17608 bytes`; the registered regression now passes its 8-KiB retained-future-state ceiling. This is not an RSS quota. Coverage percentage and a long-running soak were not collected; no 85% coverage or long-run stability claim is made.

New automated consumer tests actually execute library APIs:

- Generated audio/video metadata, application JPEG generation, PCM frame counts, mute processing, seeked/gain-configured transcoding, concurrent same-output rejection, cancellation, timeout and output overflow.
- Real FFmpeg VP8/Opus RTP through application continuity and publisher to two native receivers, then disconnect and publisher reuse.
- Offer-before-candidate signaling staging and cleanup.
- Generated local seed, trackerless magnet metadata resolution, progressive independent reader/seek, GET/HEAD/suffix/invalid ranges, concurrency, admission and reservation cleanup.
- The actual application ManagedTorrent reader serving exact bytes through the library bridge and closing its listening socket.

Existing `http_controls_change_real_media_and_preserve_webrtc` and seek/EOF/history tests also pass, exercising application pause/resume/seek/volume/stop over real processes and local peers. These do not establish audible TeamSpeak playback or decoded lip-sync.

## Measurements

One measured four-test consumer run used `/usr/bin/time -l <consumer-test-executable> --nocapture --test-threads=1`. Fixtures are generated 64x48 VP8/Opus (2.2 seconds), stereo 48-kHz PCM WAV, and a generated 262,144-byte torrent payload. Two local viewers, one encoder thread, 100-kbit/s requested video bitrate; no public discovery/STUN/TURN. These are single-host short-run observations, not universal thresholds.

| Measurement                                          | Observed result                                                                                       |
| ---------------------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| Entire measured command                              | 4.73 seconds real, 0.49 seconds user CPU, 0.18 seconds system CPU                                     |
| macOS time maximum resident set size                 | 33,259,520 bytes                                                                                      |
| macOS time peak memory footprint                     | 9,093,624 bytes; a separate OS accounting metric, not interchangeable with RSS                        |
| Two-viewer connection startup                        | 501 ms                                                                                                |
| First audio/video track-arrival difference, viewer 1 | 1 ms; transport-arrival proxy, not decoded A/V lip-sync/drift                                         |
| Media operations after fixture generation            | 312 ms                                                                                                |
| Retained media fixture files                         | 468,417 logical bytes; 475,136 bytes reported by filesystem allocated-block accounting                |
| Torrent startup plus range operations                | 6 ms on local seeded fixture                                                                          |
| Seek to byte 196,608 and 64-byte read                | 841 microseconds                                                                                      |
| Full 262,144-byte loopback GET                       | 499,599,777 bytes/s in one already-seeded tiny RAM/cache workload; not internet BitTorrent throughput |
| Torrent logical reservation                          | 262,288 bytes at the checkpoint; asserted zero after shutdown and reader/bridge release               |
| Isolated REST application warm-snapshot startup      | 1,518 ms, excluding Cargo compilation                                                                 |
| Idle REST application snapshot                       | 38,272 KiB RSS and 3.46 seconds accumulated process CPU at that checkpoint                            |
| Isolated application data snapshot                   | 720 KiB allocated via `du -sk`, including its local DB/cache/upload data                              |

OS command statistics are not a bound for every child process or total system memory. Subprocess and process RSS were not sampled continuously. Physical-device disk writes, GPU consumption, long-run memory slope and decoded A/V drift were not measured. Fixture snapshots exclude Cargo build caches and do not imply a disk quota.

The real native application returned HTTP 200 for health, local login, generated WAV upload, sound listing and bot status. Stored uploaded duration was asserted as 500 ms; bot status was asserted disconnected. It was stopped with SIGINT and exited normally. No TeamSpeak connection was initiated.

## Security findings and release blockers

The library still reports RUSTSEC-2026-0620 (curve25519-dalek 4.1.3 through DTLS/x25519-dalek 2) and RUSTSEC-2026-0293 (ringbuf 0.4.8 through librqbit-utp). The published upstream constraints remain incompatible with patched releases. No ignore or forced major patch was added.

SoundBot's baseline HEAD lockfile already contained all affected versions below; integration did not introduce them:

- `soundbot-server -> p256 0.13.2 -> elliptic-curve 0.13.8 -> crypto-bigint 0.5.5`: RUSTSEC-2026-0387.
- Direct curve25519-dalek 4.1.3 and the shared DTLS path: RUSTSEC-2026-0620.
- `librqbit 9.1.0 -> librqbit-utp 0.7.0 -> ringbuf 0.4.8`: RUSTSEC-2026-0293.
- `rusqlite 0.35.0 -> libsqlite3-sys 0.33.0`: RUSTSEC-2026-0459.
- Build dependency `utoipa-swagger-ui 9.0.2 -> zip 3.0.0`: RUSTSEC-2026-0548, 0429, 0367, 0368, 0369 and 0545.

The last two application dependency migrations and TeamSpeak protocol cryptography need their own compatible upgrade review. This local integration does not certify that graph as secure. Library license checks used the unchanged policy and reported no license errors. Release remains blocked by advisories, root frontend lint, untested platforms, Docker execution and real TeamSpeak validation.

## Local commands and isolation

From `/Users/pacheco/Desktop`:

```sh
./pentelho-soundbar/.local/streamforge/run start
```

The API binds `127.0.0.1:13030`; OpenAPI is at `/docs`. The runner does not read production environment configuration. It requires the local-only marker and confines TMPDIR to its isolated data directory. Credentials are in the Git-excluded, mode-0600 `.local/streamforge/env`; do not print or commit them. Local admin username is `local`. Data, media and identities stay under `.local/streamforge/data`. Default manual TeamSpeak destinations are loopback ports 19987/19922; no autoconnect, auto-channel loop or public DHT warm-up is started.

With cargo-audit and cargo-deny on PATH, run every validation gate with:

```sh
./pentelho-soundbar/.local/streamforge/run test
```

On this machine the installed security tools currently reside in `/private/tmp/streamforge-tools/bin`; prepend that directory to PATH if needed. The test command returns nonzero while the documented advisories/lint findings remain. Do not treat this as permission to skip those checks.

Once Docker Desktop is running and approved:

```sh
./pentelho-soundbar/.local/streamforge/run docker
```

The private Compose project uses named build contexts for both existing repositories, preserving the relative Cargo layout without cloning or widening a production Dockerfile. Only explicit source/manifests/migrations/assets are copied. Its default context excludes private credentials/data. It binds the host port to loopback, uses a separate `.local/streamforge/docker-data` mount and maps the invoking user's UID/GID. Native and Docker runners share port 13030 and must not run simultaneously. Production Dockerfiles/deployment files are unchanged; the local path dependency is not a portable production build input, so use the private recipe and do not deploy this working tree.

The private `run`, `env`, `Dockerfile`, `compose.yaml`, `.dockerignore` and data directories are excluded through `.git/info/exclude`. The example source and tests are ordinary local reviewable repository changes, not secrets. No global Git settings or repository paths were renamed.

## Manual TeamSpeak 6 checklist — not executed

1. Start a dedicated non-production TeamSpeak 6 test server and client. Use separate server/query ports and accounts; do not reuse production identities, credentials or databases. The runner defaults to loopback 19987/19922 and never autoconnects.
2. Start the isolated runner. Authenticate against port 13030 and inspect `/docs`. Do not launch the default frontend proxy against port 3030; it is not configured for this isolated runner.
3. Explicitly connect the local bot only after confirming the test server/query endpoints and channel permissions. Verify the generated identity lives inside the isolated data directory.
4. Use generated or openly licensed local media through existing application import/library paths. Confirm audible audio, visible VP8 video and Opus negotiation in TeamSpeak, including a second viewer joining mid-stream.
5. Confirm SDP audio-first/sendonly ordering, stream ID, and offer-before-candidate signaling with the real client. Do not log TURN credentials or authentication tokens.
6. Exercise pause/resume, forward/backward seek, volume changes, stop, queue transitions, natural EOF, viewer leave/rejoin and the eight-viewer limit. Verify sequence/SSRC/PictureID continuity and no unexpected reconnect of unchanged viewers.
7. Assess audible/visible A/V sync using a generated synchronization fixture over a meaningful duration. Track decoded drift separately from network arrival timing.
8. If public torrent validation is separately approved, use a legal public fixture and validate private-torrent restrictions, SSRF policy, persisted DHT recovery, progressive buffering and seek. Do not enable the existing commercial-media swarm tests.
9. Interrupt playback and disconnect viewers; check FFmpeg children, sockets, temporary storage and memory over a longer soak. Stop the local runner and Docker project, retaining only its isolated diagnostic data.
10. Record client/server versions, platform, hardware, codecs, configuration and observed failures. Any StreamForge bug needs a new timestamped registered regression before fixing it.

## Modified files

SoundBot: Cargo.toml/lock; audio/video probes; the shared streamforge_media adapter; video RTP wrapper/pipeline/player; TeamSpeak WebRTC adapter; torrent engine Range adapter and its new unit test; `tests/streamforge_local.rs`; `examples/local_streamforge.rs`; this report and the four required phase status documents. The pre-existing workflow modification is not part of this work.

StreamForge: FFmpeg and WebRTC modules; new JPEG/bridge tests in the existing FFmpeg target; the registered timestamped future-state regression; API/changelog, compatibility assessment, ADR 0005 and the consumer validation record. Existing functionality/tests are retained. All changes remain local.
