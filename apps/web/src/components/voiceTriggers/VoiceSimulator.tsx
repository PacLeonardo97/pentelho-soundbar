import { useMutation, useQueryClient } from "@tanstack/react-query";
import { FlaskConical } from "lucide-react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { voiceActionLabels } from "../../features/voice-triggers/model";
import { voiceSimulatorSchema } from "../../features/voice-triggers/schema";
import { useAppForm } from "../../forms/form";
import { Alert, Button, Panel, SectionHeading } from "../ui";
import { VoiceDiagnosticAlert } from "./VoiceDiagnosticAlert";

export function VoiceSimulator() {
  const client = useQueryClient();
  const simulate = useMutation({
    mutationFn: voiceTriggerApi.simulate,
    onSuccess: () => client.invalidateQueries({ queryKey: ["/voice-triggers/history"] }),
  });
  const form = useAppForm({
    defaultValues: { text: "Pentelho, toca a música Daft Punk" },
    validators: { onSubmit: voiceSimulatorSchema },
    onSubmit: async ({ value }) => {
      try {
        await simulate.mutateAsync(value.text);
      } catch {
        /* O erro da mutação é exibido abaixo. */
      }
    },
  });
  const result = simulate.data;

  return (
    <Panel
      as="form"
      aria-labelledby="voice-simulator-title"
      onSubmit={(event) => {
        event.preventDefault();
        void form.handleSubmit();
      }}
    >
      <SectionHeading
        id="voice-simulator-title"
        title="Simulador textual"
        description="Testa a correspondência no serviço sem capturar áudio nem executar a ação."
      />
      <form.AppField name="text">
        {(input) => (
          <input.TextArea
            id="voice-simulator-text"
            label="Frase de teste"
            tooltip="Digite uma frase como você falaria no TeamSpeak (ex.: 'Pentelho, toca a música Daft Punk'). Testa a palavra de ativação, a correspondência e os parâmetros sem executar a ação real."
            rows={3}
            required
            placeholder="Pentelho, toca a música Daft Punk"
          />
        )}
      </form.AppField>
      <Button className="mt-4" type="submit" disabled={simulate.isPending}>
        <FlaskConical size={17} /> {simulate.isPending ? "Testando…" : "Testar comando"}
      </Button>
      {simulate.isError && (
        <div className="mt-4">
          <VoiceDiagnosticAlert error={simulate.error} />
        </div>
      )}
      {result && (
        <div className="mt-5 grid gap-3" aria-live="polite">
          <Alert tone={result.recognized ? "success" : "error"}>{result.message}</Alert>
          <dl className="grid gap-3 rounded-xl border border-[#2c3749] bg-[#111a29] p-4 text-sm">
            <div className="flex justify-between gap-4">
              <dt className="text-slate-400">Confiança</dt>
              <dd className="font-medium tabular-nums text-slate-100">
                {Math.round(result.confidence * 100)}%
              </dd>
            </div>
            {result.matchedTrigger && (
              <>
                <div className="flex justify-between gap-4">
                  <dt className="text-slate-400">Comando</dt>
                  <dd className="text-right font-medium text-slate-100">
                    {result.matchedTrigger.name}
                  </dd>
                </div>
                <div className="flex justify-between gap-4">
                  <dt className="text-slate-400">Ação simulada</dt>
                  <dd className="text-right text-slate-100">
                    {voiceActionLabels[result.matchedTrigger.action]}
                  </dd>
                </div>
              </>
            )}
            {result.phraseMatched && (
              <div>
                <dt className="text-slate-400">Frase correspondente</dt>
                <dd className="mt-1 text-slate-100">{result.phraseMatched}</dd>
              </div>
            )}
            {Object.keys(result.parameters).length > 0 && (
              <div>
                <dt className="text-slate-400">Parâmetros extraídos</dt>
                <dd className="mt-1 break-words font-mono text-xs text-blue-200">
                  {JSON.stringify(result.parameters)}
                </dd>
              </div>
            )}
            {result.responseTts && (
              <div>
                <dt className="text-slate-400">Resposta falada</dt>
                <dd className="mt-1 text-slate-100">“{result.responseTts}”</dd>
              </div>
            )}
          </dl>
        </div>
      )}
    </Panel>
  );
}
