import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { z } from "zod";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { readKwsFile } from "../../features/voice-triggers/kws-models";
import { useAppForm } from "../../forms/form";
import { Modal } from "../Modal";
import { Alert, Button, FileInput, StatusBadge } from "../ui";
import { VoiceDiagnosticAlert } from "./VoiceDiagnosticAlert";

const schema = z.object({
  word: z.string().trim().min(1, "Informe a palavra de ativação").max(80, "Use até 80 caracteres"),
  files: z
    .array(z.instanceof(File))
    .min(1, "Adicione pelo menos uma amostra WAV")
    .max(64, "Limite de 64 amostras")
    .refine(
      (files) =>
        files.every(
          (file) => /\.wav$/i.test(file.name) && file.size > 0 && file.size <= 10 * 1024 * 1024,
        ),
      "Selecione arquivos WAV de até 10 MiB, não vazios",
    ),
});

export function KwsModelModal({ word = "", onClose }: { word?: string; onClose: () => void }) {
  const client = useQueryClient();
  const upload = useMutation({
    mutationFn: async ({ file, word }: { file: File; word: string }) =>
      voiceTriggerApi.importKwsModel({
        filename: file.name,
        wakeWord: word,
        dataBase64: await readKwsFile(file),
      }),
  });
  const form = useAppForm({
    defaultValues: { word, files: [] as File[] },
    validators: { onSubmit: schema },
    onSubmit: async ({ value }) => {
      // Sequential imports bound memory and preserve successful uploads on retry.
      for (const file of value.files) {
        try {
          await upload.mutateAsync({ file, word: value.word.trim() });
          form.setFieldValue("files", (files) => files.filter((item) => item !== file));
          await client.invalidateQueries({ queryKey: ["/voice-triggers/models"], exact: true });
          void client.invalidateQueries({
            queryKey: ["/voice-triggers/engine/providers"],
            exact: true,
          });
        } catch {
          return;
        }
      }

      onClose();
    },
  });

  return (
    <form.Subscribe selector={(state) => state.isSubmitting}>
      {(pending) => (
        <Modal
          title={word ? `Adicionar amostras: ${word}` : "Criar modelo Wake Word"}
          onClose={onClose}
          closeDisabled={pending}
          className="max-w-2xl"
        >
          <form
            className="grid gap-4"
            onSubmit={(event) => {
              event.preventDefault();
              void form.handleSubmit();
            }}
          >
            <p className="text-sm text-slate-400">
              Grave a mesma palavra em cada amostra, sem música ou fala do bot. O servidor valida a
              fala e normaliza para PCM 16 bits, mono, 16 kHz. Máximo: 10 MiB e 30 segundos por WAV;
              64 amostras no total. Prefira a palavra isolada. O cadastro usa minúsculas e remove
              acentos.
            </p>
            <form.AppField name="word">
              {(field) => (
                <field.TextInput
                  id="kws-word"
                  label="Palavra de ativação"
                  required
                  disabled={Boolean(word) || pending}
                />
              )}
            </form.AppField>
            <form.Field name="files">
              {(field) => (
                <div className="grid gap-3">
                  <FileInput
                    multiple
                    resetOnSelect
                    accept=".wav,audio/wav"
                    label="Adicionar amostras WAV"
                    disabled={pending}
                    onFilesChange={(files) =>
                      form.setFieldValue("files", (current) => [
                        ...current,
                        ...files.filter(
                          (file) =>
                            !current.some(
                              (existing) =>
                                `${existing.name}-${existing.lastModified}-${existing.size}` ===
                                `${file.name}-${file.lastModified}-${file.size}`,
                            ),
                        ),
                      ])
                    }
                  />
                  {field.state.value.map((file) => (
                    <LocalSample
                      key={`${file.name}-${file.lastModified}-${file.size}`}
                      file={file}
                      disabled={pending}
                      onRemove={() =>
                        form.setFieldValue("files", (current) =>
                          current.filter((item) => item !== file),
                        )
                      }
                    />
                  ))}
                  {field.state.meta.errors.map((error, index) => (
                    <Alert key={index}>{typeof error === "string" ? error : error?.message}</Alert>
                  ))}
                </div>
              )}
            </form.Field>
            {upload.isError && (
              <div>
                <p className="text-sm">
                  Falha na amostra {upload.variables?.file.name}. As amostras anteriores já foram
                  salvas.
                </p>
                <VoiceDiagnosticAlert error={upload.error} />
              </div>
            )}
            <Button type="submit" disabled={pending}>
              {pending ? "Validando e salvando…" : "Salvar modelo Wake Word"}
            </Button>
          </form>
        </Modal>
      )}
    </form.Subscribe>
  );
}

function LocalSample({
  file,
  disabled,
  onRemove,
}: {
  file: File;
  disabled: boolean;
  onRemove: () => void;
}) {
  const [url, setUrl] = useState<string>();
  const [playbackError, setPlaybackError] = useState(false);
  useEffect(() => {
    const preview = URL.createObjectURL(file);
    setUrl(preview);

    return () => URL.revokeObjectURL(preview);
  }, [file]);

  return (
    <div className="grid gap-2 rounded-lg border border-slate-700 p-3">
      <span className="text-sm">{file.name}</span>
      <StatusBadge tone="info">Aguardando validação no servidor</StatusBadge>
      {playbackError && (
        <Alert>
          Não foi possível reproduzir este WAV no navegador. A validação final será feita ao salvar.
        </Alert>
      )}
      <audio
        controls
        preload="metadata"
        onError={() => setPlaybackError(true)}
        src={url}
        aria-label={`Ouvir ${file.name}`}
      >
        <track kind="captions" label="Amostra da palavra de ativação" />
      </audio>
      <Button type="button" variant="secondary" disabled={disabled} onClick={onRemove}>
        Remover amostra {file.name}
      </Button>
    </div>
  );
}
