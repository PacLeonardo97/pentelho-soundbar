import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { groupKwsModels } from "../../features/voice-triggers/kws-models";
import { useApi } from "../../hooks/useApi";
import type { VoiceEngineProviderHealth, VoiceModelInfo } from "../../types/voiceTriggers";
import { Button, ConfirmDialog, CountBadge, StatusBadge } from "../ui";
import { KwsModelModal } from "./KwsModelModal";
import { VoiceDiagnosticAlert } from "./VoiceDiagnosticAlert";

export function KwsModels({ models }: { models: VoiceModelInfo[] }) {
  const [editing, setEditing] = useState<string>();
  const health = useApi<VoiceEngineProviderHealth[]>("/voice-triggers/engine/providers");
  const native = health.data?.find((provider) => provider.providerId === "native_kws");

  return (
    <>
      {groupKwsModels(models).map(({ word, samples }) => (
        <li key={word} className="grid gap-3 py-4">
          <div className="flex flex-wrap items-center gap-3">
            <strong>Wake Word: {word}</strong>
            <CountBadge value={samples.length} />
            <span>amostras</span>
            <StatusBadge
              tone={samples.some((sample) => !sample.validationError) ? "success" : "danger"}
            >
              {samples.some((sample) => !sample.validationError)
                ? "Modelo validado"
                : "Amostras inválidas"}
            </StatusBadge>
            <StatusBadge
              tone={
                native?.state === "operational" ? "success" : health.isPending ? "info" : "danger"
              }
            >
              {native?.state === "operational"
                ? "KWS operacional"
                : health.isPending
                  ? "Consultando motor KWS"
                  : "Motor KWS indisponível"}
            </StatusBadge>
            {samples.some((sample) => sample.validationError) && (
              <StatusBadge tone="warning">Há amostras inválidas</StatusBadge>
            )}
            {samples.some((sample) => sample.active) && (
              <StatusBadge tone="primary">Ativo</StatusBadge>
            )}
          </div>
          <p className="text-sm text-slate-400">
            KWS nativo · MFCC/DTW · Use o seletor de Wake Word para ativar e o Laboratório & Sessões
            para testar o reconhecimento.
          </p>
          <Button variant="secondary" onClick={() => setEditing(word)}>
            Adicionar amostras: {word}
          </Button>
          {samples.map((sample) => (
            <StoredSample key={sample.id} sample={sample} />
          ))}
        </li>
      ))}
      {editing !== undefined && (
        <KwsModelModal word={editing} onClose={() => setEditing(undefined)} />
      )}
    </>
  );
}

function StoredSample({ sample }: { sample: VoiceModelInfo }) {
  const client = useQueryClient();
  const [playing, setPlaying] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const preview = useQuery({
    queryKey: ["/voice-triggers/models", "native_kws", sample.id, "preview"],
    queryFn: ({ signal }) => voiceTriggerApi.previewKwsSample(sample.id, signal),
    enabled: playing,
  });
  const remove = useMutation({
    mutationFn: () => voiceTriggerApi.removeModel("native_kws", sample.id),
    onSuccess: async () => {
      setConfirming(false);
      client.removeQueries({
        queryKey: ["/voice-triggers/models", "native_kws", sample.id, "preview"],
      });
      await client.invalidateQueries({ queryKey: ["/voice-triggers/models"], exact: true });
      void client.invalidateQueries({
        queryKey: ["/voice-triggers/engine/providers"],
        exact: true,
      });
    },
  });

  return (
    <div className="grid gap-2 rounded-lg border border-slate-700 p-3">
      <span className="break-all font-mono text-xs">
        {sample.id} · {sample.sizeLabel}
      </span>
      {sample.validationError && <VoiceDiagnosticAlert error={new Error(sample.validationError)} />}
      <div className="flex flex-wrap gap-2">
        <Button variant="secondary" onClick={() => setPlaying(!playing)}>
          {playing ? "Fechar reprodução" : "Ouvir amostra"}
        </Button>
        <Button
          variant="secondary"
          disabled={sample.active || sample.loaded}
          title={
            sample.active ? "Selecione outro modelo antes de remover a amostra ativa" : undefined
          }
          onClick={() => setConfirming(true)}
        >
          Remover amostra
        </Button>
      </div>
      {playing && preview.isPending && <StatusBadge tone="info">Carregando áudio</StatusBadge>}
      {playing && preview.data && (
        <audio
          controls
          preload="metadata"
          aria-label={`Ouvir ${sample.id}`}
          src={`data:audio/wav;base64,${preview.data.audioBase64}`}
        >
          <track kind="captions" label="Amostra da palavra de ativação" />
        </audio>
      )}
      {playing && preview.error && <VoiceDiagnosticAlert error={preview.error} />}
      <ConfirmDialog
        open={confirming}
        title="Remover amostra WAV?"
        description={sample.id}
        variant="danger"
        pending={remove.isPending}
        error={remove.error?.message}
        onCancel={() => setConfirming(false)}
        onConfirm={() => remove.mutate()}
      />
    </div>
  );
}
