//! Persistent supervised NDJSON IPC worker runtime (Stage 11: `VER-133`).
//!
//! Keeps heavy external/FFI runtimes resident across requests using line-delimited JSON
//! over stdin/stdout pipes, enforcing per-request timeouts, healthcheck pings, crash
//! signal classification, exponential backoff, and circuit-breaking via [`WorkerSupervisor`].

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::domain::voice::engine::{
    VoiceError, WorkerHealthSnapshot, WorkerSupervisor, WorkerSupervisorPolicy,
};
use crate::shared::error::{AppError, AppResult};

struct RunningChild {
    child: Child,
    stdin: ChildStdin,
    stdout_rx: Receiver<Result<String, String>>,
}

impl RunningChild {
    fn terminate(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for RunningChild {
    fn drop(&mut self) {
        self.terminate();
    }
}

/// Supervised persistent subprocess communicating via line-delimited JSON (NDJSON) over
/// stdin/stdout with per-request timeout, ping healthcheck, and circuit breaker protection.
pub struct SupervisedIpcWorker {
    supervisor: WorkerSupervisor,
    running: Option<RunningChild>,
    default_timeout: Duration,
}

impl SupervisedIpcWorker {
    #[must_use]
    pub fn new(
        worker_name: impl Into<String>,
        policy: WorkerSupervisorPolicy,
        default_timeout: Duration,
    ) -> Self {
        Self {
            supervisor: WorkerSupervisor::new(worker_name, policy),
            running: None,
            default_timeout: default_timeout.max(Duration::from_millis(250)),
        }
    }

    #[must_use]
    pub fn health(&self) -> WorkerHealthSnapshot {
        self.supervisor.snapshot()
    }

    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.running.is_some()
    }

    #[must_use]
    pub fn worker_pid(&self) -> Option<u32> {
        self.running.as_ref().map(|r| r.child.id())
    }

    /// Gracefully terminates any running worker process (e.g. on model switch or shutdown).
    pub fn stop(&mut self) {
        if let Some(mut running) = self.running.take() {
            running.terminate();
        }
    }

    /// Spawns the supervised worker directly from `program` and `args` so callers never need
    /// to construct `std::process::Command` directly.
    pub fn ensure_started_program(
        &mut self,
        program: &std::path::Path,
        args: &[&str],
    ) -> AppResult<()> {
        self.ensure_started(|| {
            let mut cmd = Command::new(program);
            cmd.args(args);
            cmd
        })
    }

    /// Ensures the worker subprocess is spawned and healthy, respecting the circuit breaker.
    pub fn ensure_started<F>(&mut self, build_cmd: F) -> AppResult<()>
    where
        F: FnOnce() -> Command,
    {
        if self.running.is_some() {
            return Ok(());
        }
        let now = Instant::now();
        if !self.supervisor.can_accept_work(now) {
            return Err(AppError::service_unavailable(
                "Worker de voz em circuit breaker após falhas repetidas; aguarde cooldown",
            ));
        }

        let mut cmd = build_cmd();
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn().map_err(|err| {
            self.supervisor
                .record_crash(None, format!("spawn failed: {err}"), Instant::now());
            AppError::service_unavailable(format!("Falha ao iniciar worker persistente: {err}"))
        })?;

        let stdin = child.stdin.take().ok_or_else(|| {
            let _ = child.kill();
            AppError::internal("Worker IPC sem pipe stdin")
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            let _ = child.kill();
            AppError::internal("Worker IPC sem pipe stdout")
        })?;

        let (tx, rx) = mpsc::channel::<Result<String, String>>();
        std::thread::Builder::new()
            .name("voice-ipc-stdout".to_owned())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => {
                            let _ = tx.send(Err("worker stdout closed (EOF)".to_owned()));
                            break;
                        }
                        Ok(_) => {
                            if tx
                                .send(Ok(line.trim_end_matches(['\r', '\n']).to_owned()))
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(err) => {
                            let _ = tx.send(Err(format!("stdout read error: {err}")));
                            break;
                        }
                    }
                }
            })
            .map_err(|err| {
                let _ = child.kill();
                AppError::internal(format!("Falha ao criar thread leitora IPC: {err}"))
            })?;

        self.running = Some(RunningChild {
            child,
            stdin,
            stdout_rx: rx,
        });
        self.supervisor.mark_ready();
        Ok(())
    }

    /// Sends one JSON line request and waits up to `timeout` for one JSON line response.
    /// Automatically kills and records crashes/timeouts in [`WorkerSupervisor`].
    pub fn request<Req, Resp>(&mut self, req: &Req, timeout: Option<Duration>) -> AppResult<Resp>
    where
        Req: Serialize,
        Resp: DeserializeOwned,
    {
        let timeout = timeout.unwrap_or(self.default_timeout);
        let payload = serde_json::to_string(req)
            .map_err(|err| AppError::internal(format!("Falha ao serializar IPC request: {err}")))?;

        let write_result = {
            let running = self
                .running
                .as_mut()
                .ok_or_else(|| AppError::service_unavailable("Worker IPC não iniciado"))?;
            writeln!(running.stdin, "{payload}").and_then(|()| running.stdin.flush())
        };

        if let Err(err) = write_result {
            return Err(
                self.worker_failure_error(&format!("Worker IPC encerrado durante envio: {err}"))
            );
        }

        let recv_result = {
            let running = self
                .running
                .as_ref()
                .ok_or_else(|| AppError::service_unavailable("Worker IPC não iniciado"))?;
            running.stdout_rx.recv_timeout(timeout)
        };

        let line = match recv_result {
            Ok(Ok(line)) => line,
            Ok(Err(io_err)) => {
                return Err(self.worker_failure_error(&format!("Worker IPC falhou: {io_err}")));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err(self.worker_failure_error(&format!(
                    "Timeout no worker IPC após {} ms",
                    timeout.as_millis()
                )));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(self.worker_failure_error("Worker IPC desconectado inesperadamente"));
            }
        };

        serde_json::from_str::<Resp>(&line).map_err(|err| {
            AppError::internal(format!("Resposta JSON inválida do worker IPC: {err}"))
        })
    }

    fn worker_failure_error(&mut self, reason: &str) -> AppError {
        self.handle_worker_failure(reason);
        let health = self.health();
        VoiceError::recoverable(
            health.worker_name,
            format!(
                "{reason}; worker exit_code={:?}; signal={}",
                health.last_exit_code,
                health
                    .last_signal_name
                    .as_deref()
                    .unwrap_or("não identificado"),
            ),
        )
        .context("worker", None, None)
        .into()
    }

    fn handle_worker_failure(&mut self, reason: &str) {
        let exit_code = self.running.take().and_then(|mut r| {
            let mut status = r.child.try_wait().ok().flatten();
            if status.is_none() {
                std::thread::sleep(Duration::from_millis(15));
                status = r.child.try_wait().ok().flatten();
            }
            let code = status.and_then(exit_status_to_posix_code);
            r.terminate();
            code
        });
        let backoff = self
            .supervisor
            .record_crash(exit_code, reason, Instant::now());
        tracing::warn!(
            target: "soundbot::voice::worker",
            exit_code,
            reason,
            next_backoff_ms = backoff.map(|d| u64::try_from(d.as_millis()).unwrap_or(0)),
            "persistent voice IPC worker crashed or timed out"
        );
    }
}

fn exit_status_to_posix_code(status: std::process::ExitStatus) -> Option<i32> {
    if let Some(code) = status.code() {
        return Some(code);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal().map(|sig| 128 + sig)
    }
    #[cfg(not(unix))]
    {
        None
    }
}
