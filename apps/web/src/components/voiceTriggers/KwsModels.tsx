import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Mic } from "lucide-react";
import { useState } from "react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { groupKwsModels } from "../../features/voice-triggers/kws-models";
import { useApi } from "../../hooks/useApi";
import type { VoiceEngineProviderHealth, VoiceModelInfo } from "../../types/voiceTriggers";
import { Accordion, Button, ConfirmDialog, CountBadge, StatusBadge } from "../ui";
import { KwsModelModal } from "./KwsModelModal";
import { VoiceDiagnosticAlert } from "./VoiceDiagnosticAlert";

export function KwsModels({ models }: { models: VoiceModelInfo[] }) {
  const [editing, setEditing] = useState<string>();
  const health = useApi<VoiceEngineProviderHealth[]>("/voice-triggers/engine/providers");
  const native = health.data?.find((provider) => provider.providerId === "native_kws");

  return (
    <>
      {groupKwsModels(models).map(({ word, samples }) => {
        const hasValidSamples = samples.some((sample) => !sample.validationError);
        const hasInvalidSamples = samples.some((sample) => sample.validationError);
        const isActive = samples.some((sample) => sample.active);
        const isOperational = native?.state === "operational";

        return (
          <li key={word} className="py-3">
            <Accordion
              header={
                <div className="flex min-w-0 items-center gap-3.5">
                  <div
                    className="
                      grid size-11 shrink-0 place-items-center
                      rounded-xl bg-[#223252] text-indigo-300
                    "
                  >
                    <Mic size={19} />
                  </div>

                  <div className="grid min-w-0 flex-1 gap-2">
                    <div className="flex flex-wrap items-center gap-2">
                      <strong className="break-all text-slate-100">Wake Word: {word}</strong>

                      <CountBadge value={samples.length} />

                      <span className="text-sm text-slate-400">
                        {samples.length === 1 ? "amostra" : "amostras"}
                      </span>
                    </div>

                    <div className="flex flex-wrap items-center gap-2">
                      <StatusBadge tone={hasValidSamples ? "success" : "danger"}>
                        {hasValidSamples ? "Modelo validado" : "Amostras inválidas"}
                      </StatusBadge>

                      <StatusBadge
                        tone={isOperational ? "success" : health.isPending ? "info" : "danger"}
                      >
                        {isOperational
                          ? "Palavra de ativação pronta"
                          : health.isPending
                            ? "Verificando palavra de ativação"
                            : "Detecção da palavra de ativação indisponível"}
                      </StatusBadge>

                      {hasInvalidSamples && (
                        <StatusBadge tone="warning">Há amostras inválidas</StatusBadge>
                      )}

                      {isActive && <StatusBadge tone="primary">Ativo</StatusBadge>}
                    </div>
                  </div>
                </div>
              }
            >
              <p className="text-sm text-slate-400">
                Modelo local (MFCC/DTW). Use o seletor de palavra de ativação para configurar e abra
                Testes e Sessões para testar o reconhecimento.
              </p>

              <Button variant="secondary" onClick={() => setEditing(word)}>
                Adicionar amostras: {word}
              </Button>

              {samples.map((sample) => (
                <StoredSample key={sample.id} sample={sample} />
              ))}
            </Accordion>
          </li>
        );
      })}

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
