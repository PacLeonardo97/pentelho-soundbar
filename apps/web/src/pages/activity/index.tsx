import {
  AlertCircle,
  Eye,
  Loader2,
  Maximize,
  Minimize,
  RefreshCw,
  Tv,
  Volume2,
  VolumeX,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { VideoDiagnosticsPanel } from "../../components/nowPlaying/VideoDiagnosticsPanel";
import { Slider } from "../../components/Slider";
import { Button } from "../../components/ui/Button";
import { UpdateAvailableBanner } from "../../components/UpdateAvailableBanner";
import {
  type ActivityAuthSession,
  type ActivitySessionSnapshot,
  activityStreamUrl,
  authenticateDiscordActivity,
  fetchActivityConfig,
  fetchActivitySession,
  parseDiscordActivityContext,
  refreshActivityToken,
  revokeActivityToken,
} from "../../lib/discord-activity";
import {
  createWebmMsePlayer,
  type MsePlayerState,
  type PlayerQualityMetrics,
  type WebmMsePlayerHandle,
} from "../../lib/webm-mse-player";
import type { NowPlayingVideoDiagnostics } from "../../types/nowPlaying";
import { videoTime } from "../../types/video";

type Phase =
  | { kind: "loading" }
  | { kind: "disabled" }
  | { kind: "outside_discord" }
  | { kind: "error"; message: string }
  | { kind: "ready"; auth: ActivityAuthSession };

const VOLUME_STORAGE_KEY = "soundbot.activity.volume";
const MUTED_STORAGE_KEY = "soundbot.activity.muted";

function readInitialVolume(): number {
  try {
    const raw = window.localStorage.getItem(VOLUME_STORAGE_KEY);
    const parsed = raw ? Number(raw) : 80;

    return Number.isFinite(parsed) ? Math.min(100, Math.max(0, Math.round(parsed))) : 80;
  } catch {
    return 80;
  }
}

function readInitialMuted(): boolean {
  try {
    return window.localStorage.getItem(MUTED_STORAGE_KEY) === "true";
  } catch {
    return false;
  }
}

function ActivityHeader({
  phase,
  session,
}: {
  phase: Phase;
  session: ActivitySessionSnapshot | null;
}) {
  return (
    <header className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-800/80 px-4 py-3">
      <div className="flex min-w-0 items-center gap-2.5">
        <Tv size={18} className="shrink-0 text-indigo-400" />
        <div className="min-w-0">
          <h1 className="truncate text-sm font-semibold text-slate-50">
            {session?.active && session.title ? session.title : "Pentelho Soundbar — Vídeo"}
          </h1>
          <p className="truncate text-xs text-slate-400">
            {phase.kind === "ready"
              ? `Conectado como ${phase.auth.user.username}`
              : "Discord Activity"}
          </p>
        </div>
      </div>
      {session?.active && (
        <div className="flex items-center gap-3 text-xs text-slate-300">
          <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/15 px-2.5 py-0.5 font-medium text-emerald-300">
            AO VIVO
          </span>
          <span className="inline-flex items-center gap-1 tabular-nums">
            <Eye size={14} /> {session.viewers}
          </span>
          <span className="tabular-nums text-slate-400">
            {videoTime(session.position)}
            {session.duration ? ` / ${videoTime(session.duration)}` : ""}
          </span>
        </div>
      )}
    </header>
  );
}

function ActivityStatusNotice({
  phase,
  onRetry,
}: {
  phase: Exclude<Phase, { kind: "ready" }>;
  onRetry: () => void;
}) {
  if (phase.kind === "loading") {
    return (
      <div className="flex flex-col items-center gap-3 text-sm text-slate-300">
        <Loader2 size={28} className="animate-spin text-indigo-400" />
        <p>Autenticando sessão na Discord Activity…</p>
      </div>
    );
  }

  if (phase.kind === "disabled") {
    return (
      <div className="max-w-md rounded-xl border border-slate-800 bg-slate-900/70 p-6 text-center">
        <h2 className="text-base font-semibold text-slate-50">Discord Activity desativada</h2>
        <p className="mt-2 text-sm text-slate-400">
          O administrador precisa ativar <code>DISCORD_ACTIVITY_ENABLED=true</code> e configurar as
          credenciais OAuth2 no servidor para transmitir vídeos no Discord.
        </p>
      </div>
    );
  }

  if (phase.kind === "outside_discord") {
    return (
      <div className="max-w-md rounded-xl border border-slate-800 bg-slate-900/70 p-6 text-center">
        <h2 className="text-base font-semibold text-slate-50">Abra pelo Discord</h2>
        <p className="mt-2 text-sm text-slate-400">
          Esta interface de vídeo funciona exclusivamente dentro de um canal de voz do Discord. Use
          o comando <code>watch</code> do bot no servidor para gerar o convite oficial da Activity.
        </p>
      </div>
    );
  }

  return (
    <div className="max-w-md rounded-xl border border-rose-800/70 bg-rose-950/40 p-6 text-center">
      <h2 className="text-base font-semibold text-rose-200">Não foi possível conectar</h2>
      <p className="mt-2 text-sm text-rose-300/90">{phase.message}</p>
      <Button className="mt-4" onClick={onRetry}>
        <RefreshCw size={15} /> Tentar novamente
      </Button>
    </div>
  );
}

function ActivityStageOverlays({
  active,
  streamStatus,
  errorMessage,
  onUnlock,
  onReconnect,
}: {
  active: boolean;
  streamStatus: MsePlayerState;
  errorMessage: string | null;
  onUnlock: () => void;
  onReconnect: () => void;
}) {
  if (!active) {
    return (
      <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 bg-slate-950/90 p-6 text-center">
        <Tv size={36} className="text-slate-500" />
        <p className="text-base font-medium text-slate-200">
          Nenhum vídeo sendo transmitido para o Discord
        </p>
        <p className="max-w-sm text-xs text-slate-400">
          Inicie um vídeo selecionando o destino <strong>Discord</strong> na interface web do
          Pentelho Soundbar. A reprodução começará automaticamente aqui.
        </p>
      </div>
    );
  }

  if (streamStatus === "autoplay_blocked") {
    return (
      <div className="absolute inset-0 flex items-center justify-center bg-black/70">
        <Button onClick={onUnlock}>
          <Volume2 size={16} /> Iniciar reprodução com áudio
        </Button>
      </div>
    );
  }

  if (streamStatus === "error") {
    return (
      <div
        role="alert"
        className="absolute inset-0 flex flex-col items-center justify-center gap-3 bg-black/80 p-6 text-center"
      >
        <AlertCircle size={28} className="text-rose-400" aria-hidden="true" />
        <p className="max-w-md text-xs text-rose-200">
          {errorMessage ?? "Não foi possível reproduzir o stream de vídeo."}
        </p>
        <Button variant="secondary" onClick={onReconnect}>
          <RefreshCw size={14} /> Reconectar
        </Button>
      </div>
    );
  }

  if (
    streamStatus === "connecting" ||
    streamStatus === "buffering" ||
    streamStatus === "reconnecting"
  ) {
    return (
      <div className="pointer-events-none absolute inset-0 flex items-center justify-center bg-black/50 px-4">
        <div className="flex items-center gap-2 rounded-full bg-slate-900/90 px-4 py-2 text-xs text-slate-200">
          <Loader2 size={14} className="animate-spin text-indigo-400" />
          <span>
            {errorMessage ??
              (streamStatus === "reconnecting"
                ? "Reconectando transmissão…"
                : "Carregando vídeo ao vivo…")}
          </span>
        </div>
      </div>
    );
  }

  return null;
}

function ActivityVideoStage({
  viewerToken,
  session,
}: {
  viewerToken: string;
  session: ActivitySessionSnapshot | null;
}) {
  const [streamStatus, setStreamStatus] = useState<MsePlayerState>("idle");
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [playerMetrics, setPlayerMetrics] = useState<PlayerQualityMetrics | null>(null);
  const [diagnosticsOpen, setDiagnosticsOpen] = useState(false);
  const [volume, setVolume] = useState<number>(readInitialVolume);
  const [muted, setMuted] = useState<boolean>(readInitialMuted);
  const [fullscreen, setFullscreen] = useState(false);

  const stageRef = useRef<HTMLDivElement | null>(null);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const playerRef = useRef<WebmMsePlayerHandle | null>(null);
  const tokenRef = useRef(viewerToken);
  tokenRef.current = viewerToken;

  useEffect(() => {
    const el = videoRef.current;
    if (!el) return;

    el.volume = volume / 100;
    el.muted = muted;
    try {
      window.localStorage.setItem(VOLUME_STORAGE_KEY, String(volume));
      window.localStorage.setItem(MUTED_STORAGE_KEY, String(muted));
    } catch {
      // Ignore storage quota restrictions inside sandboxed iframes.
    }
  }, [volume, muted]);

  useEffect(() => {
    function onFullscreenChange() {
      setFullscreen(document.fullscreenElement === stageRef.current);
    }

    document.addEventListener("fullscreenchange", onFullscreenChange);

    return () => document.removeEventListener("fullscreenchange", onFullscreenChange);
  }, []);

  const activeSessionId = session?.active && session.sessionId ? session.sessionId : null;

  useEffect(() => {
    const el = videoRef.current;
    if (!el) return;

    if (!activeSessionId) {
      playerRef.current?.close();
      playerRef.current = null;
      el.removeAttribute("src");
      el.load();
      setStreamStatus("idle");
      setStatusMessage(null);
      setPlayerMetrics(null);

      return;
    }

    const handle = createWebmMsePlayer({
      video: el,
      streamUrl: activityStreamUrl(),
      headers: () => ({ Authorization: `Bearer ${tokenRef.current}` }),
      onStateChange: (nextState, message) => {
        setStreamStatus(nextState);
        setStatusMessage(message);
      },
      onMetrics: setPlayerMetrics,
    });
    playerRef.current = handle;

    return () => {
      handle.close();
      if (playerRef.current === handle) playerRef.current = null;
    };
  }, [activeSessionId]);

  const serverDiagnostics = useMemo<NowPlayingVideoDiagnostics | null>(() => {
    if (!session) return null;

    return {
      active: session.active,
      sessionId: session.sessionId ?? null,
      target: "discord",
      transport: "http_webm",
      state: session.state,
      resolution: session.resolution ?? null,
      fps: session.fps ?? null,
      bitrateKbps: session.bitrateKbps ?? null,
      viewers: session.viewers,
      audioCodec: "opus",
      videoCodec: "vp8",
      webm: session.serverMetrics ?? null,
    };
  }, [session]);

  async function toggleFullscreen() {
    const node = stageRef.current;
    if (!node) return;

    if (document.fullscreenElement === node) {
      await document.exitFullscreen().catch(() => undefined);
    } else {
      await node.requestFullscreen().catch(() => undefined);
    }
  }

  async function unlockPlayback() {
    const el = videoRef.current;
    if (!el) return;

    try {
      await el.play();
      setStreamStatus("playing");
      setStatusMessage(null);
    } catch {
      setStreamStatus("autoplay_blocked");
    }
  }

  return (
    <div
      ref={stageRef}
      className="relative flex w-full max-w-5xl flex-col overflow-hidden rounded-xl border border-slate-800 bg-black shadow-2xl"
    >
      <div className="relative aspect-video w-full bg-black">
        <video ref={videoRef} playsInline autoPlay className="h-full w-full object-contain">
          <track kind="captions" />
        </video>
        <ActivityStageOverlays
          active={Boolean(activeSessionId)}
          streamStatus={streamStatus}
          errorMessage={statusMessage}
          onUnlock={() => void unlockPlayback()}
          onReconnect={() => playerRef.current?.reconnect()}
        />
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3 border-t border-slate-800/90 bg-slate-950/90 px-4 py-2.5">
        <div className="flex items-center gap-2.5">
          <button
            type="button"
            aria-label={muted ? "Ativar áudio" : "Silenciar áudio"}
            className="rounded-lg p-1.5 text-slate-200 hover:bg-slate-800"
            onClick={() => setMuted((prev) => !prev)}
          >
            {muted || volume === 0 ? <VolumeX size={18} /> : <Volume2 size={18} />}
          </button>
          <div className="w-28">
            <Slider
              aria-label="Volume local da Activity"
              min={0}
              max={100}
              value={muted ? 0 : volume}
              onChange={(event) => {
                const next = Number(event.target.value);
                setVolume(next);
                if (next > 0 && muted) setMuted(false);
              }}
            />
          </div>
          <span className="w-9 text-xs tabular-nums text-slate-400">{muted ? 0 : volume}%</span>
        </div>

        <div className="flex items-center gap-2">
          {activeSessionId && (
            <button
              type="button"
              aria-label="Reconectar vídeo"
              className="rounded-lg p-1.5 text-slate-300 hover:bg-slate-800"
              onClick={() => playerRef.current?.reconnect()}
            >
              <RefreshCw size={16} />
            </button>
          )}
          <button
            type="button"
            aria-label={fullscreen ? "Sair da tela cheia" : "Tela cheia"}
            className="rounded-lg p-1.5 text-slate-300 hover:bg-slate-800"
            onClick={() => void toggleFullscreen()}
          >
            {fullscreen ? <Minimize size={16} /> : <Maximize size={16} />}
          </button>
        </div>
      </div>

      <VideoDiagnosticsPanel
        open={diagnosticsOpen}
        onToggle={() => setDiagnosticsOpen((prev) => !prev)}
        server={serverDiagnostics}
        player={playerMetrics}
        className="bg-slate-950/95"
      />
    </div>
  );
}

export function DiscordActivityPage() {
  const [phase, setPhase] = useState<Phase>({ kind: "loading" });
  const [session, setSession] = useState<ActivitySessionSnapshot | null>(null);
  const viewerToken = phase.kind === "ready" ? phase.auth.viewerToken : null;

  const bootstrap = useCallback(async () => {
    setPhase({ kind: "loading" });

    try {
      const config = await fetchActivityConfig();
      if (!config.enabled || !config.clientId) {
        setPhase({ kind: "disabled" });

        return;
      }

      const ctx = parseDiscordActivityContext();
      if (!ctx) {
        setPhase({ kind: "outside_discord" });

        return;
      }

      const auth = await authenticateDiscordActivity(config.clientId, ctx);
      setPhase({ kind: "ready", auth });
    } catch (err) {
      setPhase({
        kind: "error",
        message: err instanceof Error ? err.message : "Erro ao iniciar a Discord Activity.",
      });
    }
  }, []);

  useEffect(() => {
    void bootstrap();
  }, [bootstrap]);

  useEffect(() => {
    if (!viewerToken) return;

    let cancelled = false;
    const controller = new AbortController();

    async function poll() {
      if (!viewerToken) return;

      try {
        const snap = await fetchActivitySession(viewerToken, controller.signal);
        if (!cancelled) setSession(snap);
      } catch (err) {
        if (!cancelled && !controller.signal.aborted) {
          setPhase({
            kind: "error",
            message: err instanceof Error ? err.message : "Sessão encerrada ou expirada.",
          });
        }
      }
    }

    void poll();

    const pollTimer = window.setInterval(() => {
      void poll();
    }, 3000);

    // Renew viewer token proactively every 10 minutes (before 15-minute TTL expires).
    const refreshTimer = window.setInterval(
      () => {
        void refreshActivityToken(viewerToken, controller.signal)
          .then((refreshed) => {
            if (cancelled) return;

            setPhase((current) =>
              current.kind === "ready"
                ? {
                    kind: "ready",
                    auth: {
                      ...current.auth,
                      viewerToken: refreshed.viewerToken,
                      expiresIn: refreshed.expiresIn,
                    },
                  }
                : current,
            );
          })
          .catch(() => undefined);
      },
      10 * 60 * 1000,
    );

    const onUnload = () => {
      void revokeActivityToken(viewerToken);
    };

    window.addEventListener("pagehide", onUnload);

    return () => {
      cancelled = true;
      controller.abort();
      window.clearInterval(pollTimer);
      window.clearInterval(refreshTimer);
      window.removeEventListener("pagehide", onUnload);
    };
  }, [viewerToken]);

  const activityVersionUrl =
    typeof window !== "undefined" && window.location.hostname.endsWith(".discordsays.com")
      ? "/.proxy/version.json"
      : "/version.json";

  return (
    <main className="flex min-h-screen flex-col bg-[#0b1220] text-slate-100">
      <ActivityHeader phase={phase} session={session} />
      <div className="px-4 pt-3">
        <UpdateAvailableBanner manifestUrl={activityVersionUrl} enabled={phase.kind === "ready"} />
      </div>
      <section className="flex flex-1 flex-col items-center justify-center p-4">
        {phase.kind === "ready" ? (
          <ActivityVideoStage viewerToken={phase.auth.viewerToken} session={session} />
        ) : (
          <ActivityStatusNotice phase={phase} onRetry={() => void bootstrap()} />
        )}
      </section>
    </main>
  );
}
