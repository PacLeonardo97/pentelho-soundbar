import { useMutation, useQueryClient } from "@tanstack/react-query";
import { CheckCircle2, Download, Mic, SlidersHorizontal, Trash2, Volume2 } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router-dom";

import { Alert, Button, Empty, PageHeader, Panel, SectionHeading } from "../../components/ui";
import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { useApi } from "../../hooks/useApi";
import { cx } from "../../lib/class-names";
import type { VoiceModelInfo } from "../../types/voiceTriggers";

type KindFilter = "all" | "tts" | "stt";

export function VoiceModels() {
  const client = useQueryClient();
  const [filter, setFilter] = useState<KindFilter>("all");
  const [activeModelKey, setActiveModelKey] = useState<string | null>(null);
  const { data: models, isPending, error } = useApi<VoiceModelInfo[]>("/voice-triggers/models");

  const refreshModels = () => {
    void client.invalidateQueries({ queryKey: ["/voice-triggers/models"], exact: true });
    void client.invalidateQueries({ queryKey: ["/voice-triggers/providers"], exact: true });
    void client.invalidateQueries({ queryKey: ["/voice-triggers/status"], exact: true });
  };

  const install = useMutation({
    mutationFn: (modelId: string) => voiceTriggerApi.installModel(modelId),
    onMutate: (modelId) => setActiveModelKey(`install:${modelId}`),
    onSuccess: refreshModels,
    onSettled: () => setActiveModelKey(null),
  });

  const remove = useMutation({
    mutationFn: ({ provider, id }: { provider: string; id: string }) =>
      voiceTriggerApi.removeModel(provider, id),
    onMutate: ({ provider, id }) => setActiveModelKey(`remove:${provider}:${id}`),
    onSuccess: refreshModels,
    onSettled: () => setActiveModelKey(null),
  });

  const items = (models ?? []).filter((item) => filter === "all" || item.kind === filter);
  const installedCount = (models ?? []).filter((item) => item.installed).length;

  return (
    <>
      <PageHeader
        title="Modelos de Voz"
        description="Instale e gerencie modelos offline de reconhecimento (Vosk) e síntese de fala (Piper / eSpeak NG)."
      />

      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap gap-2" role="group" aria-label="Filtrar modelos de voz">
          {(
            [
              ["all", "Todos"],
              ["tts", "TTS (Voz / Piper & eSpeak)"],
              ["stt", "STT (Reconhecimento / Vosk)"],
            ] as const
          ).map(([value, label]) => (
            <Button
              key={value}
              variant={filter === value ? "primary" : "secondary"}
              aria-pressed={filter === value}
              onClick={() => setFilter(value)}
            >
              {label}
            </Button>
          ))}
        </div>
        <div className="flex flex-wrap items-center gap-3">
          {models && (
            <span className="text-sm text-slate-400">
              {installedCount} de {models.length} instalados
            </span>
          )}
          <Link
            to="/voice-triggers"
            className="inline-flex items-center gap-2 rounded-lg border border-[#30405a] bg-[#1a2438] px-3.5 py-2 text-sm font-medium text-slate-200 transition-colors hover:bg-[#223252]"
          >
            <SlidersHorizontal size={16} />
            Configurar Voice Triggers
          </Link>
        </div>
      </div>

      {install.isError && (
        <div className="mb-4">
          <Alert>Falha ao instalar modelo: {install.error.message}</Alert>
        </div>
      )}
      {remove.isError && (
        <div className="mb-4">
          <Alert>Falha ao remover modelo: {remove.error.message}</Alert>
        </div>
      )}
      {install.isSuccess && (
        <div className="mb-4">
          <Alert tone="success">
            Modelo &ldquo;{install.data.name}&rdquo; instalado e disponível na tela de configuração.
          </Alert>
        </div>
      )}

      <Panel>
        <SectionHeading
          title="Catálogo offline (Vosk & Piper)"
          description="Os modelos baixados ficam salvos localmente no servidor e aparecem automaticamente nos seletores de Voice Triggers."
        />
        {isPending && !models && <p role="status">Carregando modelos de voz…</p>}
        {error && !models && <Alert>{error.message}</Alert>}
        {!isPending && !error && items.length === 0 && (
          <Empty>Nenhum modelo encontrado para o filtro selecionado.</Empty>
        )}

        <ul className="divide-y divide-[#2c3749]">
          {items.map((model) => {
            const isInstalling = activeModelKey === `install:${model.id}`;
            const isRemoving = activeModelKey === `remove:${model.provider}:${model.id}`;
            const busy = install.isPending || remove.isPending;

            return (
              <li
                key={`${model.provider}:${model.id}`}
                className="flex flex-wrap items-start justify-between gap-4 py-4 first:pt-0 last:pb-0 sm:flex-nowrap sm:items-center"
              >
                <div className="flex min-w-0 flex-1 items-start gap-3.5">
                  <div className="grid size-11 shrink-0 place-items-center rounded-xl bg-[#223252] text-indigo-300">
                    {model.kind === "stt" ? <Mic size={19} /> : <Volume2 size={19} />}
                  </div>
                  <div className="grid min-w-0 gap-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <strong className="truncate text-slate-100">{model.name}</strong>
                      <span className="rounded-full border border-[#30405a] bg-[#162033] px-2.5 py-0.5 text-xs uppercase text-slate-300">
                        {model.provider}
                      </span>
                      <span className="rounded-full border border-[#30405a] bg-[#162033] px-2.5 py-0.5 text-xs text-slate-400">
                        {model.language}
                      </span>
                      <span className="text-xs text-slate-500">{model.sizeLabel}</span>
                    </div>
                    <p className="text-sm text-slate-400">{model.description}</p>
                    <small className="font-mono text-xs text-slate-500">{model.id}</small>
                  </div>
                </div>

                <div className="flex shrink-0 items-center gap-2">
                  <span
                    className={cx(
                      "inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-xs",
                      model.installed
                        ? "border-emerald-700 text-emerald-300"
                        : "border-slate-600 text-slate-400",
                    )}
                  >
                    {model.installed && <CheckCircle2 size={13} />}
                    {model.installed ? "Instalado" : "Não instalado"}
                  </span>

                  {!model.installed && model.provider !== "espeak-ng" && (
                    <Button
                      variant="primary"
                      disabled={busy}
                      onClick={() => install.mutate(model.id)}
                    >
                      <Download size={15} />
                      {isInstalling ? "Instalando…" : "Instalar"}
                    </Button>
                  )}

                  {model.installed && model.removable && (
                    <Button
                      variant="secondary"
                      disabled={busy}
                      onClick={() => remove.mutate({ provider: model.provider, id: model.id })}
                    >
                      <Trash2 size={15} />
                      {isRemoving ? "Removendo…" : "Remover"}
                    </Button>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      </Panel>
    </>
  );
}
