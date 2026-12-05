# StreamForge stage8 local consumer validation — 2026-12-05

## Scope and ownership

The application was tested against /Users/pacheco/Desktop/streamforge and its
vendor/librqbit using the local root .cargo/config.toml. This machine-specific
file is excluded through .git/info/exclude; it is not versioned. The normal
manifest retains the published exact-version policy. The local Cargo.lock only
changes the source identity of streamforge-rs0.1.0 and librqbit9.1.0; no versions
were upgraded. Do not commit this development resolution as a published graph.
The original lock snapshot is retained in /private/tmp/soundbar-stage8-lock-before.

Cargo metadata confirmed the library and engine manifest paths in that checkout.
Source changes triggered a security audit of the actual isolated lock snapshot.
The library's own Cargo.lock remained unchanged. No production media mechanism,
application contract, deployment file or workflow was replaced in this block.
Migration-debt entries remain intact. No commit/push/tag/release/publication occurred.

## Functional commands and outcomes

From the Soundbar repository root with the excluded override active:

```sh
cargo fmt --manifest-path apps/server-rust/Cargo.toml --all -- --check
cargo check --manifest-path apps/server-rust/Cargo.toml --locked --all-targets --all-features
cargo clippy --manifest-path apps/server-rust/Cargo.toml --locked --all-targets --all-features -- -D warnings
cargo test --manifest-path apps/server-rust/Cargo.toml --locked --all-targets --all-features
cargo build --manifest-path apps/server-rust/Cargo.toml --release --locked
```

Format/check/Clippy/release passed. The initial test run passed48unit tests and
failed the managed-torrent bridge cleanup assertion at streamforge_tests.rs:86.
A second complete run passed94tests; seven pre-existing live/opt-in tests were
ignored, not newly skipped or counted as passing. No test assertion was weakened.
The intermittent cleanup failure remains unexplained. A new permanent registered
library regression exercises joined listener and stalled-request cleanup without
claiming deterministic reproduction of the original failure.

The four tests in tests/streamforge_local.rs passed independently and in the
complete rerun: metadata/JPEG/PCM/transcoding/concurrency/errors, candidate ordering,
real A/V delivery to two consumers, trackerless local progressive Range/seek/cleanup.

Early CLI-only override metadata/check attempts with --locked failed after the
published resolution was restored. A standard excluded Cargo override now keeps
source selection explicit and consistent. The successful configured graph was
captured separately before audit/deny. No failed command is claimed as passing.

## Security results and exact paths

Tools: cargo-audit0.23.0, cargo-deny0.22.2. RustSec refreshed. Commands:

```sh
cargo audit --file /private/tmp/soundbar-stage8-resolved.lock --json
cargo deny --manifest-path apps/server-rust/Cargo.toml --metadata-path /private/tmp/soundbar-stage8-metadata.json --config ../streamforge/deny.toml --all-features check
```

The actual executions redirected JSON diagnostics to local log files and used
the absolute equivalent of the policy path. Audit exited1, deny exited5. Nine
vulnerability advisories remain in the consumer graph:

| Dependency path from soundbot-server                     | Finding                                    | Patched requirement                                         |
| -------------------------------------------------------- | ------------------------------------------ | ----------------------------------------------------------- |
| p2560.13.2 -> elliptic-curve0.13.8 -> crypto-bigint0.5.5 | RUSTSEC-2026-0387                          | crypto-bigint>=0.7.6; supported non-yanked release required |
| direct curve25519-dalek4.1.3                             | RUSTSEC-2026-0620                          | >=5.1.0                                                     |
| rusqlite0.35.0 -> libsqlite3-sys0.33.0                   | RUSTSEC-2026-0459                          | libsqlite3-sys>=0.39.0                                      |
| utoipa-swagger-ui9.0.2 -> zip3.0.0                       | RUSTSEC-2026-0548,0429,0367,0368,0369,0545 | zip>=9.0.5 covers all six                                   |

The crypto-bigint path also passes through p256's ecdsa0.16.9 and primeorder0.13.6
branches to elliptic-curve. These findings originate from application dependencies;
no incompatible-major patches were applied. Fixes need real crypto protocol,
SQLite and Swagger build validation, not forced transitive substitutions.

Chrono0.4.45 is unmaintained (RUSTSEC-2026-0543); pin-project-lite0.2.18 is yanked.
Deny additionally rejects the private application's existing UNLICENSED metadata
under the library license policy, and reports duplicate versions. This is not
permission to relicense Soundbar or ignore third-party/security failures. No
security policy was weakened and no advisory exception was added.

## Native runner and measurement

The pre-existing isolated runner was started with:

```sh
.local/streamforge/run start
```

It does not load production settings or automatically connect to TeamSpeak.
Health at http://127.0.0.1:13030/api/health returned {"ok":true}. The runner reported
startup_ms=1579 (application initialization; excludes Cargo compilation). One
idle snapshot on macOS ARM64, age49seconds: RSS25,040KiB, psCPU0.0%, direct children0,
network descriptors1. Method: lsof isolated listening PID, ps rss/%cpu/etime,
pgrep direct-child count and lsof network-descriptor count. This is neither peak
memory nor a loaded-performance/long-run result. The owned process was stopped
with SIGINT; a subsequent health connection failed, confirming port release then.

From the Desktop parent directory, the existing complete local gate command is:

```sh
./pentelho-soundbar/.local/streamforge/run test
```

It is expected to remain nonzero while the security/distribution blockers remain.
Do not present this as an approved production configuration. Existing Docker
configuration was not executed in this block. Do not start native and Docker
runners on the same port. Real TeamSpeak6, YouTube/Music, Pi5, Windows/Linux and
multi-hour soak validation remain unexecuted.

## Local evidence

Temporary logs: soundbar-stage8-local-consumer.log, soundbar-stage8-format.log,
soundbar-stage8-check.log, soundbar-stage8-clippy.log, soundbar-stage8-tests.log,
soundbar-stage8-tests-rerun.log, soundbar-stage8-release.log,
soundbar-stage8-resolved-audit.json, soundbar-stage8-deny.json,
soundbar-stage8-start.log and soundbar-stage8-idle-resources.json, all under
/private/tmp. Findings and scope are recorded here so correctness does not depend
on keeping those temporary files forever.
