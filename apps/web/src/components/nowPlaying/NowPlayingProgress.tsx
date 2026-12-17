import { formatMediaTime } from "../../types/nowPlaying";

interface NowPlayingProgressProps {
  positionMs: number | null;
  durationMs: number | null;
}

export function NowPlayingProgress({ positionMs, durationMs }: NowPlayingProgressProps) {
  const percentage =
    positionMs !== null && durationMs !== null && durationMs > 0
      ? Math.min(100, Math.max(0, (positionMs / durationMs) * 100))
      : 0;

  return (
    <div className="grid gap-2" aria-label="Progresso informado pelo bot">
      <div className="flex items-center justify-between gap-4 text-sm text-slate-400 tabular-nums">
        <span>{formatMediaTime(positionMs)}</span>
        <span>{formatMediaTime(durationMs)}</span>
      </div>
      <div
        role="progressbar"
        aria-label="Tempo decorrido"
        aria-valuemin={0}
        aria-valuemax={durationMs ?? 0}
        aria-valuenow={positionMs ?? 0}
        aria-valuetext={`${formatMediaTime(positionMs)} de ${formatMediaTime(durationMs)}`}
        className="h-2 overflow-hidden rounded-full bg-slate-700"
      >
        <div
          className="h-full rounded-full bg-blue-500 transition-[width] duration-500 motion-reduce:transition-none"
          style={{ width: `${percentage}%` }}
        />
      </div>
      <p className="text-xs text-slate-500">
        Progresso informativo; a posição não pode ser alterada.
      </p>
    </div>
  );
}
