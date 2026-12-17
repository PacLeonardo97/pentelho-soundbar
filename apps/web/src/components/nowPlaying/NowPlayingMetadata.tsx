import { Album, Radio, UserRound, Users } from "lucide-react";

import type { NowPlayingSnapshot } from "../../types/nowPlaying";
import { StatusBadge, type StatusBadgeTone } from "../StatusBadge";

const mediaTypes: Record<string, string> = {
  music: "Música",
  sound: "Som",
  video: "Vídeo",
};

const states: Record<string, { label: string; tone: StatusBadgeTone }> = {
  playing: { label: "Reproduzindo", tone: "success" },
  paused: { label: "Pausado", tone: "warning" },
  buffering: { label: "Carregando", tone: "info" },
  connecting: { label: "Conectando", tone: "info" },
  reconnecting: { label: "Reconectando", tone: "warning" },
  error: { label: "Erro na reprodução", tone: "danger" },
  idle: { label: "Parado", tone: "neutral" },
};

function mediaType(value: string | null) {
  return value ? (mediaTypes[value] ?? value) : "Tipo desconhecido";
}

export function NowPlayingMetadata({ snapshot }: { snapshot: NowPlayingSnapshot }) {
  const state = states[snapshot.state] ?? { label: snapshot.state, tone: "neutral" as const };

  return (
    <div className="grid min-w-0 content-start gap-5">
      <div className="flex flex-wrap items-center gap-2">
        <StatusBadge tone={state.tone} pulse={snapshot.state === "playing"}>
          {state.label}
        </StatusBadge>
        <span className="rounded-full border border-slate-600 px-2.5 py-0.5 text-xs text-slate-300">
          {mediaType(snapshot.mediaType)}
        </span>
      </div>

      <div className="min-w-0">
        <h2 className="break-words text-2xl font-bold tracking-tight text-slate-50 sm:text-3xl">
          {snapshot.title ?? "Título indisponível"}
        </h2>
        {snapshot.artist && <p className="mt-2 text-base text-slate-300">{snapshot.artist}</p>}
        {snapshot.album && (
          <p className="mt-1 flex items-center gap-2 text-sm text-slate-400">
            <Album size={15} aria-hidden="true" /> {snapshot.album}
          </p>
        )}
      </div>

      <dl className="grid gap-3 border-t border-[#2a3547] pt-4 text-sm sm:grid-cols-2">
        <div className="flex min-w-0 items-start gap-2">
          <Radio size={16} className="mt-0.5 shrink-0 text-slate-500" aria-hidden="true" />
          <div className="min-w-0">
            <dt className="text-slate-500">Origem</dt>
            <dd className="break-words text-slate-300">{snapshot.source ?? "Não informada"}</dd>
          </div>
        </div>
        <div className="flex min-w-0 items-start gap-2">
          <UserRound size={16} className="mt-0.5 shrink-0 text-slate-500" aria-hidden="true" />
          <div className="min-w-0">
            <dt className="text-slate-500">Solicitado por</dt>
            <dd className="break-words text-slate-300">
              {snapshot.requestedBy ?? "Não informado"}
            </dd>
          </div>
        </div>
        <div className="flex items-center gap-2 text-slate-300 sm:col-span-2">
          <Users size={16} className="shrink-0 text-slate-500" aria-hidden="true" />
          <span>
            <strong className="font-semibold text-slate-100 tabular-nums">
              {snapshot.listeners}
            </strong>{" "}
            {snapshot.listeners === 1 ? "ouvinte conectado" : "ouvintes conectados"}
          </span>
        </div>
      </dl>
    </div>
  );
}
