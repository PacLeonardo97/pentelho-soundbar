import { useMutation, useQueryClient } from "@tanstack/react-query";
import { z } from "zod";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { useAppForm } from "../../forms/form";
import { cx } from "../../lib/class-names";
import { useVoiceModelDownloads } from "../../state/voice-model-downloads";
import { Modal } from "../Modal";
import { FieldHelp } from "../Tooltip";
import { Alert, Button } from "../ui";
import { field, labelText } from "../ui-styles";

const externalModelSchema = z.object({
  provider: z.enum(["piper", "vosk"]),
  url: z
    .string()
    .trim()
    .url("Informe uma URL HTTPS válida (PiperHub, HuggingFace ou Vosk)")
    .refine((value) => value.startsWith("https://"), "A URL deve começar com https://"),
  configUrl: z
    .string()
    .trim()
    .refine(
      (value) => !value || value.startsWith("https://"),
      "A URL de configuração deve começar com https://",
    ),
  modelId: z
    .string()
    .trim()
    .max(100, "Identificador deve ter no máximo 100 caracteres")
    .refine(
      (value) => !value || /^[A-Za-z0-9._-]+$/.test(value),
      "Use apenas letras, números, hífen (-), underline (_) ou ponto (.)",
    ),
});

export function ExternalModelModal({ onClose }: { onClose: () => void }) {
  const client = useQueryClient();
  const upsertDownload = useVoiceModelDownloads((state) => state.upsert);

  const startDownload = useMutation({
    mutationFn: voiceTriggerApi.installExternalModel,
    onSuccess: (progress) => {
      upsertDownload(progress);
      void client.invalidateQueries({ queryKey: ["/voice-triggers/models"], exact: true });
      onClose();
    },
  });

  const form = useAppForm({
    defaultValues: {
      provider: "piper" as "piper" | "vosk",
      url: "",
      configUrl: "",
      modelId: "",
    },
    validators: { onSubmit: externalModelSchema },
    onSubmit: async ({ value }) => {
      try {
        await startDownload.mutateAsync({
          provider: value.provider,
          url: value.url.trim(),
          configUrl: value.configUrl.trim() || undefined,
          modelId: value.modelId.trim() || undefined,
        });
      } catch {
        /* O erro da mutação é exibido abaixo. */
      }
    },
  });

  return (
    <Modal
      title="Baixar modelo externo"
      description="Informe uma URL do PiperHub (ex.: piperhub.org/pt/model/...) ou do HuggingFace (repositório ou arquivo .onnx). O download acontece em segundo plano e o progresso aparece na lista de modelos."
      onClose={onClose}
      closeDisabled={startDownload.isPending}
      className="max-w-2xl"
    >
      <form
        className="grid gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          void form.handleSubmit();
        }}
      >
        <label className="grid gap-2" htmlFor="external-model-provider">
          <span className={cx(labelText, "inline-flex items-center gap-1.5")}>
            Provider do modelo
            <FieldHelp
              label="Provider do modelo"
              text="Escolha Piper TTS para vozes (.onnx do PiperHub ou HuggingFace) ou Vosk STT para pacotes .zip de reconhecimento de fala."
            />
          </span>
          <form.AppField name="provider">
            {(input) => (
              <input.SelectInput id="external-model-provider" className={field}>
                <option value="piper">Piper TTS (Voz .onnx — PiperHub / HuggingFace)</option>
                <option value="vosk">Vosk STT (Reconhecimento .zip)</option>
              </input.SelectInput>
            )}
          </form.AppField>
        </label>

        <form.AppField name="url">
          {(input) => (
            <input.TextInput
              id="external-model-url"
              label="URL do modelo (PiperHub ou HuggingFace)"
              placeholder="https://piperhub.org/pt/model/razo-brazilian-portuguese-voice"
              tooltip="Aceita: (1) Página de voz no PiperHub (ex.: https://piperhub.org/pt/model/razo-brazilian-portuguese-voice), (2) Repositório do HuggingFace (ex.: https://huggingface.co/Lucasllfs/Razo-piper-voice), ou (3) Link direto para arquivo .onnx / .zip."
              required
            />
          )}
        </form.AppField>

        <form.Subscribe selector={(state) => state.values.provider}>
          {(provider) =>
            provider === "piper" ? (
              <form.AppField name="configUrl">
                {(input) => (
                  <input.TextInput
                    id="external-model-config-url"
                    label="URL do arquivo .onnx.json (opcional)"
                    placeholder="Deixe vazio para detectar automaticamente"
                    tooltip="Opcional para Piper. Quando vazio, o servidor busca automaticamente o arquivo .onnx.json ou config.json da página do PiperHub ou do repositório HuggingFace."
                  />
                )}
              </form.AppField>
            ) : null
          }
        </form.Subscribe>

        <form.AppField name="modelId">
          {(input) => (
            <input.TextInput
              id="external-model-id"
              label="Identificador do modelo (opcional)"
              placeholder="Ex.: pt-BR-razo-medium (detectado automaticamente se vazio)"
              tooltip="Nome interno salvo em disco e exibido nos seletores de Voice Triggers. Se ficar em branco, será derivado automaticamente da URL."
            />
          )}
        </form.AppField>

        {startDownload.isError && <Alert>{startDownload.error.message}</Alert>}

        <div className="mt-2 flex flex-wrap items-center justify-end gap-3 border-t border-[#2c3749] pt-4">
          <Button
            type="button"
            variant="secondary"
            disabled={startDownload.isPending}
            onClick={onClose}
          >
            Cancelar
          </Button>
          <Button type="submit" disabled={startDownload.isPending}>
            {startDownload.isPending ? "Iniciando…" : "Iniciar download"}
          </Button>
        </div>
      </form>
    </Modal>
  );
}
