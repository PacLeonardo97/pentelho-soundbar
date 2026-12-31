import type { VideoMediaTarget } from "@soundbot/shared";
import { useQuery } from "@tanstack/react-query";
import { ListVideo, LoaderCircle, Play } from "lucide-react";
import { useState } from "react";

import { cx } from "../../lib/class-names";
import { mediaTargetLabel, videoTargetTabs } from "../../lib/media-target";
import { videoApi } from "../../lib/video-api";
import { formatMediaTime, type NowPlayingSnapshot } from "../../types/nowPlaying";
import { type VideoQueueItem, videoTime } from "../../types/video";

interface FloatingQueuesPanelProps {
  open: boolean;
  snapshot: NowPlayingSnapshot;
}

const TARGET_TABS = videoTargetTabs("floating-queues");

function resolveInitialTarget(target: NowPlayingSnapshot["target"]): VideoMediaTarget {
  if (target === "discord" || target === "web" || target === "teamspeak") return target;

  return "teamspeak";
}

function QueueItemsBody({
  items,
  isLoading,
  isError,
  selectedTarget,
  activeMatchesTarget,
}: {
  items: VideoQueueItem[];
  isLoading: boolean;
  isError: boolean;
  selectedTarget: VideoMediaTarget;
  activeMatchesTarget: boolean;
}) {
  const label = mediaTargetLabel(selectedTarget);

  if (isLoading) {
    return (
      <div className="flex items-center justify-center gap-2 py-4 text-xs text-slate-400">
        <LoaderCircle size={14} className="animate-spin" aria-hidden="true" />
        Consultando fila de {label}…
      </div>
    );
  }

  if (isError) {
    return (
      <p className="py-3 text-center text-xs text-amber-300">
        Não foi possível consultar a fila de {label}.
      </p>
    );
  }

  if (items.length === 0) {
    return (
      <p className="py-3 text-center text-xs text-slate-400">
        {activeMatchesTarget
          ? `Nenhum outro vídeo aguardando na fila de ${label}.`
          : `Nenhum vídeo na fila de ${label}.`}
      </p>
    );
  }

  return (
    <ol className="space-y-1">
      {items.map((entry, idx) => (
        <li
          key={entry.id}
          className="flex items-center justify-between gap-2 rounded-lg border border-slate-800/80 bg-slate-900/60 px-2.5 py-1.5 text-xs"
        >
          <div className="flex min-w-0 items-center gap-2">
            <span className="w-5 shrink-0 font-mono text-[11px] text-slate-500 tabular-nums">
              #{idx + 1}
            </span>
            <span className="truncate text-slate-200" title={entry.video.title}>
              {entry.video.title}
            </span>
          </div>
          <div className="flex shrink-0 items-center gap-1.5 text-[11px] text-slate-400 tabular-nums">
            <span>{entry.video.duration ? videoTime(entry.video.duration) : "--:--"}</span>
            <span className="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-300">
              Na fila
            </span>
          </div>
        </li>
      ))}
    </ol>
  );
}

export function FloatingQueuesPanel({ open, snapshot }: FloatingQueuesPanelProps) {
  const [selectedTarget, setSelectedTarget] = useState<VideoMediaTarget>(() =>
    resolveInitialTarget(snapshot.target),
  );

  const { data, isLoading, isError } = useQuery({
    queryKey: ["/queue", "floating-inspector", selectedTarget],
    queryFn: ({ signal }) => videoApi.queue(1, signal, selectedTarget),
    enabled: open,
    staleTime: 15_000,
    refetchInterval: open ? 30_000 : false,
    refetchIntervalInBackground: false,
    refetchOnWindowFocus: false,
  });

  if (!open) return null;

  const items = (data?.data ?? []).filter((entry) => Boolean(entry?.video));
  const totalQueued = data?.meta.total ?? items.length;
  const activeMatchesTarget =
    snapshot.active && snapshot.hasVideo && (snapshot.target ?? "teamspeak") === selectedTarget;

  return (
    <section
      data-testid="floating-queues-panel"
      aria-label="Filas de reprodução por plataforma"
      className="border-t border-slate-800/80 bg-[#0c1322] px-3 py-2.5"
    >
      <div className="mb-2 flex items-center justify-between gap-2">
        <span className="inline-flex items-center gap-1.5 text-xs font-semibold text-slate-200">
          <ListVideo size={14} className="text-blue-400" aria-hidden="true" />
          Filas de reprodução
        </span>
        <span className="rounded-full bg-slate-800 px-2 py-0.5 text-[11px] text-slate-300 tabular-nums">
          {totalQueued} na fila
        </span>
      </div>

      <div
        role="tablist"
        aria-label="Selecionar plataforma da fila"
        className="mb-2.5 grid grid-cols-3 gap-1 rounded-lg bg-slate-900/90 p-0.5"
      >
        {TARGET_TABS.map((tab) => {
          const selected = selectedTarget === tab.value;

          return (
            <button
              key={tab.value}
              id={tab.id}
              type="button"
              role="tab"
              aria-selected={selected}
              aria-controls={tab.panelId}
              onClick={() => setSelectedTarget(tab.value)}
              className={cx(
                "rounded-md px-2 py-1 text-xs font-medium transition-colors",
                selected
                  ? "bg-blue-600 text-white shadow-sm"
                  : "text-slate-400 hover:text-slate-200",
              )}
            >
              {tab.label}
            </button>
          );
        })}
      </div>

      <div
        id={`floating-queues-panel-${selectedTarget}`}
        role="tabpanel"
        aria-labelledby={`floating-queues-tab-${selectedTarget}`}
        className="max-h-48 space-y-1.5 overflow-y-auto pr-0.5"
      >
        {activeMatchesTarget && (
          <div className="rounded-lg border border-emerald-500/30 bg-emerald-950/25 px-2.5 py-1.5">
            <div className="flex items-center justify-between gap-2 text-[11px] text-emerald-300">
              <span className="inline-flex items-center gap-1 font-medium">
                <Play size={11} aria-hidden="true" /> Em reprodução
              </span>
              <span className="tabular-nums text-emerald-200/80">
                {formatMediaTime(snapshot.durationMs)}
              </span>
            </div>
            <p
              title={snapshot.title ?? "Vídeo ativo"}
              className="mt-0.5 truncate text-xs font-medium text-slate-100"
            >
              {snapshot.title ?? "Vídeo ativo"}
            </p>
          </div>
        )}

        <QueueItemsBody
          items={items}
          isLoading={isLoading}
          isError={isError}
          selectedTarget={selectedTarget}
          activeMatchesTarget={activeMatchesTarget}
        />
      </div>
    </section>
  );
}
