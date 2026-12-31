import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Activity, RefreshCw, Server, Speech } from "lucide-react";

import { cx } from "../../lib/class-names";
import { resourceOptions } from "../../lib/query-options";
import type { VoiceProvider, VoiceRecognitionStatus } from "../../types/voiceTriggers";
import { Button, Empty, Panel, SectionHeading, StatusBadge } from "../ui";

const stateCopy: Record<VoiceRecognitionStatus["state"], string> = {
  listening: "Reconhecimento ativo",
  disabled: "Reconhecimento desativado",
  degraded: "Reconhecimento degradado",
  unavailable: "Reconhecimento indisponível",
};

const stateTone: Record<VoiceRecognitionStatus["state"], string> = {
  listening: "bg-emerald-400",
  disabled: "bg-slate-500",
  degraded: "bg-amber-400",
  unavailable: "bg-rose-400",
};

export function VoiceStatus() {
  const client = useQueryClient();
  const { data, error, isFetching } = useQuery({
    ...resourceOptions<VoiceRecognitionStatus>("/voice-triggers/status"),
    refetchInterval: 60_000,
    refetchIntervalInBackground: false,
  });

  return (
    <Panel aria-labelledby="voice-status-title">
      <SectionHeading id="voice-status-title" title="Status do reconhecimento">
        <Button
          variant="subtle"
          icon
          aria-label="Atualizar status do reconhecimento"
          disabled={isFetching}
          onClick={() =>
            void client.invalidateQueries({ queryKey: ["/voice-triggers/status"], exact: true })
          }
        >
          <RefreshCw size={17} className={cx(isFetching && "motion-safe:animate-spin")} />
        </Button>
      </SectionHeading>
      {error && !data ? (
        <Empty>Não foi possível consultar o reconhecimento.</Empty>
      ) : !data ? (
        <p className="text-sm text-slate-400">Consultando o serviço…</p>
      ) : (
        <div>
          <div className="flex items-center gap-3">
            <span className={cx("size-2.5 shrink-0 rounded-full", stateTone[data.state])} />
            <strong className="text-slate-100">{stateCopy[data.state]}</strong>
            <Activity className="ml-auto text-slate-500" size={19} />
          </div>
          <p className="mt-3 text-sm leading-relaxed text-slate-400">{data.detail}</p>
          {data.lastRecognizedAt && (
            <p className="mt-3 text-xs text-slate-400">
              Último comando:{" "}
              <time className="tabular-nums" dateTime={data.lastRecognizedAt}>
                {new Date(data.lastRecognizedAt).toLocaleString("pt-BR")}
              </time>
            </p>
          )}
        </div>
      )}
    </Panel>
  );
}

export function VoiceProviders() {
  const { data, error } = useQuery({
    ...resourceOptions<VoiceProvider[]>("/voice-triggers/providers"),
    refetchInterval: 60_000,
    refetchIntervalInBackground: false,
  });

  return (
    <Panel aria-labelledby="voice-providers-title">
      <SectionHeading
        id="voice-providers-title"
        title="Serviços de voz"
        description="Disponibilidade e tempo de resposta informados pelo servidor."
      />
      {error && !data ? (
        <Empty>Não foi possível consultar os serviços de voz.</Empty>
      ) : !data?.length ? (
        <Empty>Nenhum serviço de voz configurado.</Empty>
      ) : (
        <ul className="divide-y divide-[#2c3749]">
          {data.map((provider) => (
            <li key={`${provider.kind}-${provider.id}`} className="py-3 first:pt-0 last:pb-0">
              <div className="flex items-center gap-3">
                {provider.kind === "stt" ? (
                  <Server size={17} className="shrink-0 text-indigo-300" />
                ) : (
                  <Speech size={17} className="shrink-0 text-indigo-300" />
                )}
                <div className="min-w-0 flex-1">
                  <strong className="block truncate text-sm text-slate-100">{provider.name}</strong>
                  <span className="text-xs uppercase text-slate-400">{provider.kind}</span>
                </div>
                <StatusBadge tone={provider.available ? "success" : "danger"}>
                  {provider.available ? "Disponível" : "Indisponível"}
                </StatusBadge>
              </div>
              <div className="mt-1.5 pl-8 text-xs text-slate-400">
                {provider.latencyMs === null ? (
                  <span>Latência indisponível</span>
                ) : (
                  <span className="tabular-nums">Latência: {provider.latencyMs} ms</span>
                )}
                {provider.error && <p className="mt-1 text-rose-300">{provider.error}</p>}
              </div>
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}
