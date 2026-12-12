import { useMutation } from "@tanstack/react-query";
import { RotateCcw, Volume2, VolumeX } from "lucide-react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import type { ActionTemplateSpec, VoiceAction } from "../../types/voiceTriggers";
import { FieldHelp } from "../Tooltip";
import { Alert, Button } from "../ui";
import { field, labelText } from "../ui-styles";
import { VoiceDiagnosticAlert } from "./VoiceDiagnosticAlert";

function renderLocalPreview(
  template: string,
  allowedVars: string[],
  ctx: Record<string, string | number | undefined>,
) {
  let out = "";
  let cursor = 0;

  while (cursor < template.length) {
    const open = template.indexOf("{", cursor);
    if (open < 0) {
      out += template.slice(cursor);
      break;
    }

    out += template.slice(cursor, open);

    const close = template.indexOf("}", open + 1);
    if (close < 0) {
      cursor = open + 1;
      continue;
    }

    const varName = template.slice(open + 1, close).trim();
    const rawVal = allowedVars.includes(varName) ? ctx[varName] : undefined;
    if (rawVal !== undefined && String(rawVal).trim()) out += String(rawVal).trim();

    cursor = close + 1;
  }

  return out
    .replace(/\s+/g, " ")
    .replace(/\s+([.,!?])/g, "$1")
    .trim();
}

export function ResponseTtsEditor({
  action,
  value,
  onChange,
  onBlur,
  specs,
}: {
  action: VoiceAction;
  value: string;
  onChange: (next: string) => void;
  onBlur: () => void;
  specs: ActionTemplateSpec[];
}) {
  const spec = specs.find((s) => s.action === action);
  const allowedVars = spec?.variables ?? [];
  const defaultTemplate = spec?.defaultTemplate ?? "";
  const preview = value.trim()
    ? renderLocalPreview(value, allowedVars, spec?.exampleContext ?? {})
    : "";

  const testTts = useMutation({
    mutationFn: () =>
      voiceTriggerApi.previewTts({
        action,
        template: value,
        speak: true,
      }),
  });

  const insertVariable = (variable: string) => {
    const token = `{${variable}}`;
    const trimmed = value.trimEnd();
    onChange(trimmed ? `${trimmed} ${token}` : token);
  };

  return (
    <div className="mt-4 grid gap-3 rounded-xl border border-[#2c3749] bg-[#131b2b] p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <label
          htmlFor="voice-trigger-response"
          className={`${labelText} inline-flex items-center gap-1.5`}
        >
          Confirmação falada antes da ação (TTS)
          <FieldHelp
            label="Confirmação falada (TTS)"
            text="Frase falada pelo bot no TeamSpeak antes de executar a ação (estilo Alexa). Requer o TTS habilitado nas configurações globais. Deixe vazio para executar sem falar."
          />
        </label>
        <div className="flex flex-wrap items-center gap-2">
          {defaultTemplate && value !== defaultTemplate && (
            <button
              type="button"
              onClick={() => onChange(defaultTemplate)}
              className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-[#30405a] bg-[#1a2438] px-2.5 py-1 text-xs text-slate-300 transition-colors hover:bg-[#223252] hover:text-slate-100"
            >
              <RotateCcw size={12} />
              Usar padrão
            </button>
          )}
          {value.trim() && (
            <button
              type="button"
              onClick={() => onChange("")}
              className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-[#30405a] bg-[#1a2438] px-2.5 py-1 text-xs text-slate-400 transition-colors hover:bg-[#223252] hover:text-slate-100"
            >
              <VolumeX size={12} />
              Desabilitar fala
            </button>
          )}
        </div>
      </div>

      <input
        id="voice-trigger-response"
        type="text"
        className={field}
        value={value}
        maxLength={500}
        placeholder={defaultTemplate || "Deixe vazio para não falar antes da ação"}
        onChange={(event) => onChange(event.target.value)}
        onBlur={onBlur}
      />

      {allowedVars.length > 0 && (
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="text-xs text-slate-400">Variáveis disponíveis:</span>
          {allowedVars.map((variable) => (
            <button
              key={variable}
              type="button"
              onClick={() => insertVariable(variable)}
              className="cursor-pointer rounded-md border border-indigo-700/60 bg-indigo-950/40 px-2 py-0.5 font-mono text-xs text-indigo-200 transition-colors hover:bg-indigo-900/60"
              title={`Inserir {${variable}} no template`}
            >
              {`{${variable}}`}
            </button>
          ))}
        </div>
      )}

      {defaultTemplate && (
        <p className="text-xs text-slate-500">
          Exemplo padrão para esta ação: <span className="text-slate-300">{defaultTemplate}</span>
        </p>
      )}

      <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-[#253147] bg-[#0f1624] px-3 py-2.5">
        <div className="min-w-0 flex-1">
          <span className="block text-[11px] font-medium uppercase tracking-wide text-slate-500">
            Prévia da fala
          </span>
          <p className="mt-0.5 text-sm text-slate-200">
            {preview || (
              <span className="italic text-slate-500">
                Confirmação falada desabilitada para este trigger.
              </span>
            )}
          </p>
        </div>
        <Button
          type="button"
          variant="secondary"
          disabled={!preview || testTts.isPending}
          onClick={() => testTts.mutate()}
        >
          <Volume2 size={15} />
          {testTts.isPending ? "Testando…" : "Testar TTS"}
        </Button>
      </div>

      {testTts.isSuccess &&
        (testTts.data.diagnostic ? (
          <VoiceDiagnosticAlert
            diagnostic={testTts.data.diagnostic}
            fallbackProvider={testTts.data.fallbackProvider}
          />
        ) : (
          <Alert tone="success">{testTts.data.message}</Alert>
        ))}
      {testTts.isError && <VoiceDiagnosticAlert error={testTts.error} />}
    </div>
  );
}
