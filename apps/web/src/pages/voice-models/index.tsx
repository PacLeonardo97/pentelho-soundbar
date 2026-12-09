import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  Download,
  Globe,
  Mic,
  SlidersHorizontal,
  Trash2,
  Volume2,
  X,
} from "lucide-react";
import { useState } from "react";
import { Link } from "react-router-dom";

import { Alert, Button, Empty, PageHeader, Panel, SectionHeading } from "../../components/ui";
import { ExternalModelModal } from "../../components/voiceTriggers/ExternalModelModal";
import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { useApi } from "../../hooks/useApi";
import { cx } from "../../lib/class-names";
import { useVoiceModelDownloads, voiceModelDownloadKey } from "../../state/voice-model-downloads";
import type { VoiceModelDownloadProgress, VoiceModelInfo } from "../../types/voiceTriggers";

type KindFilter = "all" | "tts" | "stt";

function formatBytes(bytes: number) {
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;

  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function VoiceModels() {
  const client = useQueryClient();
  const [filter, setFilter] = useState<KindFilter>("all");
  const [modalOpen, setModalOpen] = useState(false);
  const [removingKey, setRemovingKey] = useState<string | null>(null);
  const { data: models, isPending, error } = useApi<VoiceModelInfo[]>("/voice-triggers/models");
  const liveDownloads = useVoiceModelDownloads((state) => state.byKey);
  const upsertDownload = useVoiceModelDownloads((state) => state.upsert);
  const clearDownload = useVoiceModelDownloads((state) => state.clear);

  const refreshModels = () => {
    void client.invalidateQueries({ queryKey: ["/voice-triggers/models"], exact: true });
    void client.invalidateQueries({ queryKey: ["/voice-triggers/providers"], exact: true });
    void client.invalidateQueries({ queryKey: ["/voice-triggers/status"], exact: true });
  };

  const install = useMutation({
    mutationFn: (modelId: string) => voiceTriggerApi.installModel(modelId),
    onSuccess: (progress) => {
      upsertDownload(progress);
      refreshModels();
    },
  });

  const remove = useMutation({
    mutationFn: ({ provider, id }: { provider: string; id: string }) =>
      voiceTriggerApi.removeModel(provider, id),
    onMutate: ({ provider, id }) => setRemovingKey(voiceModelDownloadKey(provider, id)),
    onSuccess: (_res, { provider, id }) => {
      clearDownload(provider, id);
      refreshModels();
    },
    onSettled: () => setRemovingKey(null),
  });

  const cancel = useMutation({
    mutationFn: ({ provider, id }: { provider: string; id: string }) =>
      voiceTriggerApi.cancelModelDownload(provider, id),
    onSuccess: (_res, { provider, id }) => {
      clearDownload(provider, id);
      refreshModels();
    },
  });

  // Merge API models with live WebSocket download progress (including brand-new external models).
  const mergedModels: VoiceModelInfo[] = (() => {
    const base = (models ?? []).map((model) => {
      const key = voiceModelDownloadKey(model.provider, model.id);
      const live = liveDownloads[key];

      return live ? { ...model, download: live } : model;
    });
    const existingKeys = new Set(base.map((m) => voiceModelDownloadKey(m.provider, m.id)));
    const extraInstalling: VoiceModelInfo[] = Object.values(liveDownloads)
      .filter((dl) => !existingKeys.has(voiceModelDownloadKey(dl.provider, dl.id)))
      .map((dl) => ({
        id: dl.id,
        name: dl.name,
        provider: dl.provider,
        kind: dl.kind,
        language: "externo",
        description: "Modelo externo em instalação no servidor.",
        sizeLabel: dl.totalBytes ? formatBytes(dl.totalBytes) : "Externo",
        installed: false,
        removable: false,
        download: dl,
      }));

    return [...extraInstalling, ...base];
  })();

  const items = mergedModels.filter((item) => filter === "all" || item.kind === filter);
  const installedCount = mergedModels.filter((item) => item.installed).length;

  return (
    <>
      <PageHeader
        title="Modelos de Voz"
        description="Instale e gerencie modelos offline de reconhecimento (Vosk e Whisper multilíngue) e síntese de fala (Piper / eSpeak NG), incluindo vozes externas do PiperHub e HuggingFace."
      />

      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap gap-2" role="group" aria-label="Filtrar modelos de voz">
          {(
            [
              ["all", "Todos"],
              ["tts", "TTS (Voz / Piper & eSpeak)"],
              ["stt", "STT (Vosk & Whisper)"],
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
            <span className="text-sm tabular-nums text-slate-400">
              {installedCount} de {mergedModels.length} instalados
            </span>
          )}
          <Button variant="primary" onClick={() => setModalOpen(true)}>
            <Globe size={16} />
            Baixar modelo externo
          </Button>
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
          <Alert>Falha ao iniciar download: {install.error.message}</Alert>
        </div>
      )}
      {remove.isError && (
        <div className="mb-4">
          <Alert>Falha ao remover modelo: {remove.error.message}</Alert>
        </div>
      )}

      <Panel>
        <SectionHeading
          title="Modelos offline (Vosk, Whisper, Piper & externos)"
          description="Os modelos baixados ficam salvos localmente no servidor e aparecem automaticamente nos seletores de Voice Triggers."
        />
        {isPending && !models && <p role="status">Carregando modelos de voz…</p>}
        {error && !models && <Alert>{error.message}</Alert>}
        {!isPending && !error && items.length === 0 && (
          <Empty>Nenhum modelo encontrado para o filtro selecionado.</Empty>
        )}

        <ul className="divide-y divide-[#2c3749]">
          {items.map((model) => {
            const key = voiceModelDownloadKey(model.provider, model.id);

            return (
              <VoiceModelRow
                key={key}
                model={model}
                isRemoving={removingKey === key}
                installDisabled={install.isPending || remove.isPending}
                removeDisabled={remove.isPending}
                cancelDisabled={cancel.isPending}
                onInstall={() => install.mutate(model.id)}
                onRemove={() => remove.mutate({ provider: model.provider, id: model.id })}
                onCancel={() => cancel.mutate({ provider: model.provider, id: model.id })}
                onClearError={() => clearDownload(model.provider, model.id)}
              />
            );
          })}
        </ul>
      </Panel>

      {modalOpen && <ExternalModelModal onClose={() => setModalOpen(false)} />}
    </>
  );
}

function isDownloadActive(dl?: VoiceModelDownloadProgress) {
  return dl?.status === "resolving" || dl?.status === "downloading" || dl?.status === "extracting";
}

function modelStatusLabel(model: VoiceModelInfo, dl?: VoiceModelDownloadProgress) {
  if (dl && isDownloadActive(dl)) {
    const verb = dl.status === "extracting" ? "Extraindo" : "Instalando";

    return `${verb} · ${dl.percent}%`;
  }

  if (dl?.status === "error") return "Falhou";

  return model.installed ? "Instalado" : "Não instalado";
}

function modelStatusTone(model: VoiceModelInfo, dl?: VoiceModelDownloadProgress) {
  if (isDownloadActive(dl)) return "border-sky-600 text-sky-300";
  if (dl?.status === "error") return "border-rose-700 text-rose-300";
  if (model.installed) return "border-emerald-700 text-emerald-300";

  return "border-slate-600 text-slate-400";
}

function VoiceModelRow({
  model,
  isRemoving,
  installDisabled,
  removeDisabled,
  cancelDisabled,
  onInstall,
  onRemove,
  onCancel,
  onClearError,
}: {
  model: VoiceModelInfo;
  isRemoving: boolean;
  installDisabled: boolean;
  removeDisabled: boolean;
  cancelDisabled: boolean;
  onInstall: () => void;
  onRemove: () => void;
  onCancel: () => void;
  onClearError: () => void;
}) {
  const dl = model.download;
  const active = isDownloadActive(dl);
  const inUse = Boolean(model.active || model.loaded);

  return (
    <li className="grid gap-3 py-4 first:pt-0 last:pb-0">
      <div className="flex flex-wrap items-start justify-between gap-4 sm:flex-nowrap sm:items-center">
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
              {model.active && (
                <span className="rounded-full border border-indigo-600/70 bg-indigo-950/50 px-2.5 py-0.5 text-xs font-medium text-indigo-200">
                  Ativo
                </span>
              )}
              {model.loaded && (
                <span className="rounded-full border border-emerald-600/70 bg-emerald-950/50 px-2.5 py-0.5 text-xs font-medium text-emerald-200">
                  Carregado em memória
                </span>
              )}
            </div>
            <p className="text-sm text-slate-400">{model.description}</p>
            <small className="font-mono text-xs text-slate-500">{model.id}</small>
          </div>
        </div>

        <VoiceModelActions
          model={model}
          dl={dl}
          active={active}
          inUse={inUse}
          isRemoving={isRemoving}
          installDisabled={installDisabled}
          removeDisabled={removeDisabled}
          cancelDisabled={cancelDisabled}
          onInstall={onInstall}
          onRemove={onRemove}
          onCancel={onCancel}
        />
      </div>

      {active && dl && <VoiceModelProgressBar name={model.name} dl={dl} />}

      {dl?.status === "error" && dl.error && (
        <div className="ml-0 flex items-center justify-between gap-3 rounded-lg border border-rose-800/70 bg-rose-950/30 px-3 py-2 text-xs text-rose-200 sm:ml-14">
          <span>{dl.error}</span>
          <button
            type="button"
            className="shrink-0 rounded p-1 text-rose-300 hover:bg-rose-900/40"
            aria-label="Dispensar erro"
            onClick={onClearError}
          >
            <X size={14} />
          </button>
        </div>
      )}
    </li>
  );
}

function VoiceModelActions({
  model,
  dl,
  active,
  inUse,
  isRemoving,
  installDisabled,
  removeDisabled,
  cancelDisabled,
  onInstall,
  onRemove,
  onCancel,
}: {
  model: VoiceModelInfo;
  dl?: VoiceModelDownloadProgress;
  active: boolean;
  inUse: boolean;
  isRemoving: boolean;
  installDisabled: boolean;
  removeDisabled: boolean;
  cancelDisabled: boolean;
  onInstall: () => void;
  onRemove: () => void;
  onCancel: () => void;
}) {
  return (
    <div className="flex shrink-0 items-center gap-2">
      <span
        className={cx(
          "inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-xs tabular-nums",
          modelStatusTone(model, dl),
        )}
      >
        {model.installed && !active && <CheckCircle2 size={13} />}
        {modelStatusLabel(model, dl)}
      </span>

      {active && (
        <Button variant="secondary" disabled={cancelDisabled} onClick={onCancel}>
          <X size={15} />
          Cancelar
        </Button>
      )}

      {!model.installed && !active && model.provider !== "espeak-ng" && (
        <Button variant="primary" disabled={installDisabled} onClick={onInstall}>
          <Download size={15} />
          Instalar
        </Button>
      )}

      {model.installed && model.removable && !active && (
        <Button
          variant="secondary"
          disabled={removeDisabled || inUse}
          title={
            inUse
              ? "Selecione outro modelo nas configurações antes de remover este modelo em uso."
              : undefined
          }
          onClick={onRemove}
        >
          <Trash2 size={15} />
          {inUse ? "Em uso" : isRemoving ? "Removendo…" : "Remover"}
        </Button>
      )}
    </div>
  );
}

function VoiceModelProgressBar({ name, dl }: { name: string; dl: VoiceModelDownloadProgress }) {
  const bytesLabel =
    dl.downloadedBytes > 0
      ? ` · ${formatBytes(dl.downloadedBytes)}${dl.totalBytes ? ` / ${formatBytes(dl.totalBytes)}` : ""}`
      : "";

  return (
    <div className="ml-0 grid gap-1.5 sm:ml-14">
      <div className="flex items-center justify-between gap-2 text-xs text-slate-300">
        <span>{dl.stage || "Baixando modelo…"}</span>
        <span className="font-mono tabular-nums text-sky-300">
          {dl.percent}%{bytesLabel}
        </span>
      </div>
      <div
        role="progressbar"
        aria-label={`Progresso de instalação de ${name}`}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={dl.percent}
        className="h-2 w-full overflow-hidden rounded-full bg-[#1a2438]"
      >
        <div
          className="h-full rounded-full bg-indigo-500 transition-[width] duration-200"
          style={{ width: `${Math.max(4, Math.min(100, dl.percent))}%` }}
        />
      </div>
    </div>
  );
}
