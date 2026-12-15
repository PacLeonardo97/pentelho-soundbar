//! Persistent supervised NDJSON IPC worker runtime (Stage 11: `VER-133`).
//!
//! Keeps heavy external/FFI runtimes resident across requests using line-delimited JSON
//! over stdin/stdout pipes, enforcing per-request timeouts, healthcheck pings, crash
//! signal classification, exponential backoff, and circuit-breaking via [`WorkerSupervisor`].

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::domain::voice::engine::{
    VoiceError, WorkerHealthSnapshot, WorkerSupervisor, WorkerSupervisorPolicy,
};
use crate::shared::error::{AppError, AppResult};

const MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024;
const MAX_RESPONSE_BYTES: u64 = 256 * 1024;
type WriteRequest = (String, SyncSender<Result<(), String>>);

/// Independent control path: cancellation never waits for the request mutex or pipe I/O.
#[derive(Clone, Default)]
pub struct WorkerCancellation(Arc<Mutex<Option<Arc<Mutex<Child>>>>>, Arc<AtomicBool>);

impl WorkerCancellation {
    pub fn cancel(&self) {
        if let Some(child) = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            self.1.store(true, Ordering::Release);
            let _ = child
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .kill();
        }
    }
}

struct RunningChild {
    child: Arc<Mutex<Child>>,
    stdin_tx: SyncSender<WriteRequest>,
    stdout_rx: Receiver<Result<String, String>>,
}

impl RunningChild {
    fn terminate(&mut self) {
        let mut child = self
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = child.kill();
        let _ = child.wait();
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
    cancellation: WorkerCancellation,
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
            cancellation: WorkerCancellation::default(),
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
        self.running.as_ref().map(|r| {
            r.child
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .id()
        })
    }

    #[must_use]
    pub fn cancellation_handle(&self) -> WorkerCancellation {
        self.cancellation.clone()
    }

    /// Gracefully terminates any running worker process (e.g. on model switch or shutdown).
    pub fn stop(&mut self) {
        if let Some(mut running) = self.running.take() {
            running.terminate();
        }
        self.cancellation
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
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

        let mut stdin = child.stdin.take().ok_or_else(|| {
            let _ = child.kill();
            AppError::internal("Worker IPC sem pipe stdin")
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            let _ = child.kill();
            AppError::internal("Worker IPC sem pipe stdout")
        })?;

        let (stdin_tx, stdin_rx) = mpsc::sync_channel::<WriteRequest>(1);
        std::thread::Builder::new()
            .name("voice-ipc-stdin".to_owned())
            .spawn(move || {
                while let Ok((payload, ack)) = stdin_rx.recv() {
                    let result = writeln!(stdin, "{payload}")
                        .and_then(|()| stdin.flush())
                        .map_err(|err| err.to_string());
                    let failed = result.is_err();
                    let _ = ack.send(result);
                    if failed {
                        break;
                    }
                }
            })
            .map_err(|err| {
                let _ = child.kill();
                let _ = child.wait();
                AppError::internal(format!("Falha ao criar thread escritora IPC: {err}"))
            })?;
        let rx = spawn_stdout_reader(stdout).map_err(|err| {
            let _ = child.kill();
            let _ = child.wait();
            AppError::internal(format!("Falha ao criar thread leitora IPC: {err}"))
        })?;

        let child = Arc::new(Mutex::new(child));
        self.cancellation.1.store(false, Ordering::Release);
        *self
            .cancellation
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(child.clone());
        self.running = Some(RunningChild {
            child,
            stdin_tx,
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
        let deadline = Instant::now() + timeout;
        let payload = serde_json::to_string(req)
            .map_err(|err| AppError::internal(format!("Falha ao serializar IPC request: {err}")))?;

        if payload.len() > MAX_REQUEST_BYTES {
            return Err(AppError::bad_request(
                "Áudio excedeu o limite da requisição IPC",
            ));
        }
        let (ack, written) = mpsc::sync_channel(1);
        let write_result = {
            let running = self
                .running
                .as_mut()
                .ok_or_else(|| AppError::service_unavailable("Worker IPC não iniciado"))?;
            running.stdin_tx.try_send((payload, ack))
        };

        if let Err(err) = write_result {
            return Err(
                self.worker_failure_error(&format!("Worker IPC encerrado durante envio: {err}"))
            );
        }

        match written.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Ok(())) => {}
            Ok(Err(_)) => {
                return Err(self.worker_failure_error("Worker IPC encerrado durante envio"));
            }
            Err(_) => return Err(self.worker_failure_error("Timeout durante envio ao worker IPC")),
        }

        let recv_result = {
            let running = self
                .running
                .as_ref()
                .ok_or_else(|| AppError::service_unavailable("Worker IPC não iniciado"))?;
            running
                .stdout_rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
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

        serde_json::from_str::<Resp>(&line)
            .map_err(|_| self.worker_failure_error("Resposta JSON inválida do worker IPC"))
    }

    fn worker_failure_error(&mut self, reason: &str) -> AppError {
        if self.cancellation.1.swap(false, Ordering::AcqRel) {
            self.stop();
            let mut error =
                VoiceError::recoverable(self.health().worker_name, "Operação de voz cancelada")
                    .context("worker", None, None);
            "cancelled".clone_into(&mut error.code);
            return error.into();
        }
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
            let mut status = r
                .child
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .try_wait()
                .ok()
                .flatten();
            if status.is_none() {
                std::thread::sleep(Duration::from_millis(15));
                status = r
                    .child
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .try_wait()
                    .ok()
                    .flatten();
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

fn spawn_stdout_reader(
    stdout: std::process::ChildStdout,
) -> std::io::Result<Receiver<Result<String, String>>> {
    let (tx, rx) = mpsc::sync_channel::<Result<String, String>>(1);
    std::thread::Builder::new()
        .name("voice-ipc-stdout".to_owned())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = Vec::new();
            loop {
                line.clear();
                match (&mut reader)
                    .take(MAX_RESPONSE_BYTES + 1)
                    .read_until(b'\n', &mut line)
                {
                    Ok(0) => {
                        let _ = tx.send(Err("worker stdout closed (EOF)".to_owned()));
                        break;
                    }
                    Ok(_) => {
                        if line.len() as u64 > MAX_RESPONSE_BYTES || !line.ends_with(b"\n") {
                            let _ = tx.send(Err(
                                "Resposta IPC excedeu limite ou frame incompleto".to_owned()
                            ));
                            break;
                        }
                        if tx
                            .send(
                                String::from_utf8(line.clone())
                                    .map(|s| s.trim_end_matches(['\r', '\n']).to_owned())
                                    .map_err(|_| "Resposta IPC não é UTF-8".to_owned()),
                            )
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
        })?;
    Ok(rx)
}
