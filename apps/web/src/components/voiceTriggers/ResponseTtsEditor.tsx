import { useMutation } from "@tanstack/react-query";
import { AudioLines, Play, Plus, RotateCcw, Volume2 } from "lucide-react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import type { ActionTemplateSpec, VoiceAction } from "../../types/voiceTriggers";
import { Switch } from "../Switch";
import { FieldHelp } from "../Tooltip";
import { Alert, Button, TextField } from "../ui";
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
    <div className="mt-4 grid gap-4 rounded-xl border border-[#2c3749] bg-[#131b2b] p-4">
      {/* Header */}
      <div className="flex items-center justify-between gap-4">
        <div className="flex min-w-0 items-center gap-3">
          <div className="flex size-10 shrink-0 items-center justify-center rounded-lg bg-sky-500/10 text-sky-400">
            <AudioLines size={20} />
          </div>

          <div className="min-w-0">
            <div className="flex gap-2">
              <h3 className="text-sm font-semibold text-slate-100">Confirmação falada (TTS)</h3>
              <FieldHelp
                label="Confirmação falada (TTS)"
                text="Frase falada pelo bot no TeamSpeak antes de executar a ação (estilo Alexa). Requer o TTS habilitado nas configurações globais. Deixe vazio para executar sem falar."
              />
            </div>

            <p className="mt-0.5 text-xs text-slate-400">
              Mensagem reproduzida antes de executar a ação.
            </p>
          </div>
        </div>

        <Switch
          aria-label="Habilitar confirmação falada"
          checked={Boolean(value.trim())}
          disabled={!value.trim() && !defaultTemplate}
          onChange={(checked) => {
            onChange(checked ? defaultTemplate : "");
          }}
        />
      </div>

      <div className="border-t border-[#2c3749]" />

      {/* Message */}
      <TextField
        id="voice-trigger-response"
        label="Mensagem de confirmação"
        tooltip="Frase falada pelo bot no TeamSpeak antes de executar a ação. Requer o TTS habilitado nas configurações globais."
        type="text"
        value={value}
        maxLength={500}
        placeholder={defaultTemplate || "Digite uma mensagem"}
        onChange={(event) => onChange(event.target.value)}
        onBlur={onBlur}
      />

      {/* Variables and actions */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-1.5">
          {allowedVars.length > 0 && (
            <>
              <span className="mr-1 text-xs text-slate-400">Inserir variável:</span>

              {allowedVars.map((variable) => (
                <button
                  key={variable}
                  type="button"
                  onClick={() => insertVariable(variable)}
                  className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-indigo-700/50 bg-indigo-950/40 px-2 py-1 font-mono text-xs text-indigo-200 transition-colors hover:border-indigo-500 hover:bg-indigo-900/60"
                  title={`Inserir {${variable}} no template`}
                >
                  <Plus size={11} />
                  {`{${variable}}`}
                </button>
              ))}
            </>
          )}
        </div>

        {defaultTemplate && (
          <button
            type="button"
            disabled={value === defaultTemplate}
            onClick={() => onChange(defaultTemplate)}
            className="inline-flex shrink-0 cursor-pointer items-center gap-1.5 whitespace-nowrap text-xs text-slate-400 transition-colors hover:text-slate-100 disabled:cursor-default disabled:opacity-40"
          >
            <RotateCcw size={13} />
            Restaurar padrão
          </button>
        )}
      </div>

      {/* Preview */}
      <div className="flex flex-wrap items-center gap-3 rounded-lg border border-[#253147] bg-[#0f1624] p-3">
        <div className="flex size-10 shrink-0 items-center justify-center rounded-lg bg-slate-800/80 text-sky-400">
          <Volume2 size={18} />
        </div>

        <div className="min-w-0 flex-1">
          <span className="block text-[10px] font-semibold uppercase tracking-wider text-slate-500">
            Prévia da fala
          </span>

          <p className="mt-1 break-words text-sm leading-relaxed text-slate-200">
            {preview || (
              <span className="italic text-slate-500">Confirmação falada desabilitada.</span>
            )}
          </p>
        </div>

        <Button
          type="button"
          variant="secondary"
          className="shrink-0 whitespace-nowrap"
          disabled={!preview || testTts.isPending}
          onClick={() => testTts.mutate()}
        >
          <Play size={14} />

          {testTts.isPending ? "Testando…" : "Testar TTS"}
        </Button>
      </div>

      {/* Diagnostics */}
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
