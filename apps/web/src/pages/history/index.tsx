import type { ActivityHistoryEntry, PaginatedResponse } from "@soundbot/shared";
import { Activity, AudioLines, Mic, Music2, Video } from "lucide-react";
import { useSearchParams } from "react-router-dom";

import { ActivityStatusBadge } from "../../components/history/ActivityStatusBadge";
import { HistorySourceLink } from "../../components/HistorySourceLink";
import { SelectField } from "../../components/SelectField";
import { Alert, Button, Empty, PageHeader, Panel } from "../../components/ui";
import { useApi } from "../../hooks/useApi";
import { mediaTargetLabel } from "../../lib/media-target";

const TARGET_FILTER_OPTIONS = [
  ["", "Tudo"],
  ["teamspeak", "TeamSpeak"],
  ["discord", "Discord"],
  ["web", "Web"],
] as const;

export function History() {
  const [params, setParams] = useSearchParams();
  const requested = Number(params.get("page") ?? 1);
  const page = Number.isSafeInteger(requested) && requested > 0 ? requested : 1;
  const kind = params.get("kind") ?? "";
  const target = params.get("target") ?? "";
  const setPage = (next: number) =>
    setParams((current) => {
      const updated = new URLSearchParams(current);
      updated.set("page", String(next));

      return updated;
    });
  const setKind = (value: string) =>
    setParams((current) => {
      const updated = new URLSearchParams(current);
      updated.delete("page");
      if (value) updated.set("kind", value);
      else updated.delete("kind");

      return updated;
    });
  const setTarget = (value: string) =>
    setParams((current) => {
      const updated = new URLSearchParams(current);
      updated.delete("page");
      if (value) updated.set("target", value);
      else updated.delete("target");

      return updated;
    });
  const queryParams = new URLSearchParams({ page: String(page), limit: "20" });
  if (kind) queryParams.set("kind", kind);
  if (target) queryParams.set("target", target);

  const {
    data: response,
    isPending,
    error,
  } = useApi<PaginatedResponse<ActivityHistoryEntry>>(`/history?${queryParams.toString()}`);
  const data = response?.data ?? [];
  const categories = new Set(data.map((item) => item.kind));
  const groups = [
    ...new Set(["sound", "music", "video", "voice", "tts", "bot", ...categories]),
  ].filter((category) => categories.has(category));

  return (
    <>
      <PageHeader title="Histórico" description="Veja o que foi reproduzido e por quem." />
      <div className="mb-4 max-w-xs">
        <SelectField
          id="history-target-filter"
          label="Destino"
          value={target}
          onChange={(event) => setTarget(event.target.value)}
        >
          {TARGET_FILTER_OPTIONS.map(([value, label]) => (
            <option key={value || "all"} value={value}>
              {label}
            </option>
          ))}
        </SelectField>
      </div>
      <div className="mb-4 flex flex-wrap gap-2" role="group" aria-label="Filtrar histórico">
        {[
          ["", "Todos"],
          ["sound", "Soundboard"],
          ["music", "Música"],
          ["video", "Vídeo"],
          ["voice", "Voice Triggers"],
          ["tts", "TTS"],
          ["bot", "Bot"],
        ].map(([value, label]) => (
          <Button
            key={value}
            variant={kind === value ? "primary" : "secondary"}
            aria-pressed={kind === value}
            onClick={() => setKind(value!)}
          >
            {label}
          </Button>
        ))}
      </div>
      <Panel>
        {isPending && <p role="status">Carregando histórico…</p>}
        {error && <Alert>{error.message}</Alert>}
        {!isPending && !error && data.length === 0 && (
          <Empty>O histórico aparece depois que você reproduz uma mídia no canal.</Empty>
        )}
        {groups.map((group) => (
          <section key={group} aria-label={groupLabel(group)} className="mb-6 last:mb-0">
            <h2 className="mb-4 text-base font-semibold text-slate-100">{groupLabel(group)}</h2>
            <ul className="divide-y divide-[#2c3749]">
              {data
                .filter((item) => item.kind === group)
                .map((item) => (
                  <li
                    className="flex flex-wrap items-start gap-4 py-4 first:pt-0 last:pb-0 sm:flex-nowrap sm:items-center"
                    key={item.entry_id ?? `${item.kind}-${item.id}`}
                  >
                    <div className="grid size-11 shrink-0 place-items-center rounded-xl bg-[#223252] text-indigo-300">
                      {item.kind === "music" ? (
                        <Music2 size={19} />
                      ) : item.kind === "video" ? (
                        <Video size={19} />
                      ) : item.kind === "sound" ? (
                        <AudioLines size={19} />
                      ) : item.kind === "voice" ? (
                        <Mic size={19} />
                      ) : (
                        <Activity size={19} />
                      )}
                    </div>
                    <div className="grid min-w-0 flex-1 gap-1">
                      <strong className="truncate text-slate-100">{item.title}</strong>
                      <span className="text-sm text-slate-400">
                        {item.kind === "voice"
                          ? voiceSubtitle(item)
                          : `${item.artist ? `${item.artist} · ` : ""}Solicitado por ${
                              item.source === "web"
                                ? "admin"
                                : item.requested_name || item.requested_by
                            }`}
                      </span>
                      <small className="text-xs text-slate-500">
                        {mediaTargetLabel(item.target_adapter)} ·{" "}
                        {item.source === "teamspeak"
                          ? `TeamSpeak${item.command_name ? ` · /pentelho ${item.command_name}` : ""}`
                          : item.source === "web"
                            ? item.kind === "voice"
                              ? "Simulador de voz"
                              : "Painel"
                            : item.source === "voice"
                              ? "Voz (TeamSpeak)"
                              : item.source}{" "}
                        ·{" "}
                        <time dateTime={historyDate(item.played_at).toISOString()}>
                          {historyDate(item.played_at).toLocaleString("pt-BR")}
                        </time>
                      </small>
                      <HistorySourceLink url={historySourceUrl(item)} />
                      {item.error_message && (
                        <small className="text-xs text-rose-300">{item.error_message}</small>
                      )}
                    </div>
                    <ActivityStatusBadge status={item.status} className="ml-15 sm:ml-0" />
                  </li>
                ))}
            </ul>
          </section>
        ))}
        {response && (
          <nav
            aria-label="Paginação do histórico"
            className="mt-5 flex flex-wrap items-center justify-between gap-3"
          >
            <span className="text-sm text-slate-400">
              Página {response.meta.page} de {Math.max(1, response.meta.totalPages)} ·{" "}
              {response.meta.total} registros
            </span>
            <div className="flex gap-2">
              <Button
                variant="secondary"
                disabled={!response.meta.hasPreviousPage}
                onClick={() => setPage(page - 1)}
              >
                Anterior
              </Button>
              <Button
                variant="secondary"
                disabled={!response.meta.hasNextPage}
                onClick={() => setPage(page + 1)}
              >
                Próxima
              </Button>
            </div>
          </nav>
        )}
      </Panel>
    </>
  );
}

function groupLabel(kind: string) {
  return (
    (
      {
        sound: "Soundboard",
        music: "Música",
        video: "Vídeo",
        voice: "Voice Triggers",
        tts: "Text-to-Speech",
        bot: "Bot",
      } as Record<string, string>
    )[kind] ?? kind
  );
}

function voiceSubtitle(item: ActivityHistoryEntry) {
  const spoken = typeof item.metadata?.spoken_text === "string" ? item.metadata.spoken_text : "";
  const phrase =
    typeof item.metadata?.phrase_matched === "string" ? item.metadata.phrase_matched : "";
  const action =
    item.action ?? (typeof item.metadata?.action === "string" ? item.metadata.action : "");
  const confidence =
    typeof item.metadata?.confidence === "number" && item.metadata.confidence > 0
      ? `${Math.round(item.metadata.confidence * 100)}%`
      : "";
  const parts = [
    spoken && `Ouvido: “${spoken}”`,
    phrase && `Feito: “${phrase}”`,
    action,
    confidence,
  ].filter(Boolean);

  return parts.length > 0 ? parts.join(" · ") : "Execução por comando de voz";
}

function historyDate(value: string) {
  return new Date(/(?:Z|[+-]\d{2}:\d{2})$/.test(value) ? value : value.replace(" ", "T") + "Z");
}

function historySourceUrl(item: ActivityHistoryEntry): string | undefined {
  const video = item.metadata?.video as
    { provider?: string; sourceUrl?: string; torrent?: { infoHash?: string } } | undefined;
  if (typeof video?.sourceUrl === "string" && video.sourceUrl) return video.sourceUrl;
  if (video?.provider === "torrent" && typeof video.torrent?.infoHash === "string")
    return `magnet:?xt=urn:btih:${video.torrent.infoHash}`;

  const musicUrl = item.metadata?.source_url;
  if (typeof musicUrl === "string" && musicUrl) return musicUrl;

  return undefined;
}
