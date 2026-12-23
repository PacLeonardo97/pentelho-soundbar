import type { Sound } from "@soundbot/shared";
import { useSelector } from "@tanstack/react-form";
import { useRef, useState } from "react";
import { z } from "zod";

import { Modal } from "../../components/Modal";
import { Alert, Button, FileInput, Slider, TextField } from "../../components/ui";
import { useAppForm } from "../../forms/form";
import { useResourceMutation } from "../../hooks/useResourceMutation";
import { type AudioRange, AudioTrimmer } from "./AudioTrimmer";
import { SoundPreview } from "./SoundPreview";

type Entry = {
  id: string;
  range?: AudioRange;
  file?: File;
  name: string;
  volume: number;
  error?: string;
};

const entrySchema = z.object({
  id: z.string(),
  name: z
    .string()
    .trim()
    .min(1)
    .refine((name) => new TextEncoder().encode(name).length <= 100),
  volume: z.number().int().min(0).max(100),
});

export function SoundFormModal({ sound, onClose }: { sound?: Sound; onClose: () => void }) {
  const change = useResourceMutation();
  const nextId = useRef(0);
  const [sending, setSending] = useState(false);
  const form = useAppForm({
    defaultValues: {
      entries: (sound
        ? [{ id: String(sound.id), name: sound.name, volume: sound.volume }]
        : []) as Entry[],
    },
    validators: { onSubmit: z.object({ entries: z.array(entrySchema).min(1) }) },
    onSubmit: async ({ value }) => {
      setSending(true);

      const failures: Entry[] = [];
      try {
        for (const entry of value.entries) {
          try {
            if (entry.file) {
              const body = new FormData();
              body.append("name", entry.name.trim());
              body.append("volume", String(entry.volume));
              body.append("file", entry.file);
              if (entry.range) {
                body.append("trim_start_ms", String(entry.range.start));
                body.append("trim_end_ms", String(entry.range.end));
              }

              await change.mutateAsync({ path: "/sounds", method: "POST", body });
            } else if (sound) {
              await change.mutateAsync({
                path: `/sounds/${sound.id}`,
                method: "PATCH",
                body: { name: entry.name.trim(), volume: entry.volume },
              });
            }
          } catch (error) {
            failures.push({
              ...entry,
              error: error instanceof Error ? error.message : "Não foi possível salvar o som.",
            });
          }
        }

        if (failures.length) form.setFieldValue("entries", failures);
        else onClose();
      } finally {
        setSending(false);
      }
    },
  });
  const entries = useSelector(form.store, (state) => state.values.entries);
  const invalid = entries.some((entry) => !entrySchema.safeParse(entry).success);

  return (
    <Modal
      title={sound ? "Editar som" : "Enviar som"}
      onClose={onClose}
      closeDisabled={sending}
      className="max-w-2xl"
    >
      <form
        className="grid gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          void form.handleSubmit();
        }}
      >
        {!sound && (
          <FileInput
            variant="dropzone"
            multiple
            resetOnSelect
            disabled={sending}
            accept=".mp3,.ogg,.oga,.wav,.flac,.m4a"
            label="Selecione ou arraste arquivos de áudio"
            onFilesChange={(files) =>
              form.setFieldValue("entries", (current) => [
                ...current,
                ...files.map((file) => ({
                  id: String(nextId.current++),
                  file,
                  name: file.name.replace(/\\.[^.]+$/, "").slice(0, 100),
                  volume: 50,
                })),
              ])
            }
          />
        )}
        {entries.map((entry, index) => (
          <fieldset
            key={entry.id}
            disabled={sending}
            className="grid gap-2 rounded border border-slate-600 p-3"
          >
            {entry.file && <legend className="text-sm">{entry.file.name}</legend>}
            <form.Field name={`entries[${index}].name`}>
              {(field) => (
                <TextField
                  label="Nome do som"
                  value={field.state.value}
                  onBlur={field.handleBlur}
                  onChange={(event) => field.handleChange(event.target.value)}
                />
              )}
            </form.Field>
            <form.Field name={`entries[${index}].volume`}>
              {(field) => (
                <label>
                  Volume individual ({field.state.value}%)
                  <Slider
                    value={field.state.value}
                    onChange={(event) => field.handleChange(event.currentTarget.valueAsNumber)}
                  />
                </label>
              )}
            </form.Field>
            {entry.file ? (
              <AudioTrimmer
                file={entry.file}
                volume={entry.volume}
                range={entry.range}
                onChange={(range) =>
                  form.setFieldValue("entries", (current) =>
                    current.map((item) => (item.id === entry.id ? { ...item, range } : item)),
                  )
                }
              />
            ) : (
              sound && (
                <SoundPreview source={`/api/sounds/${sound.id}/stream`} volume={entry.volume} />
              )
            )}
            {entry.error && <Alert tone="error">{entry.error}</Alert>}
            {!sound && (
              <Button
                type="button"
                variant="secondary"
                onClick={() => form.removeFieldValue("entries", index)}
              >
                Remover arquivo
              </Button>
            )}
          </fieldset>
        ))}
        {invalid && (
          <Alert tone="error">Informe um nome válido de até 100 caracteres para cada som.</Alert>
        )}
        <Button type="submit" disabled={sending || !entries.length || invalid}>
          {sending ? "Salvando…" : sound ? "Salvar alterações" : "Enviar sons"}
        </Button>
      </form>
    </Modal>
  );
}
