import type { Sound } from "@soundbot/shared";
import { useSelector } from "@tanstack/react-form";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { AudioLines, Upload } from "lucide-react";
import { useState } from "react";
import { z } from "zod";

import { Action } from "../../components/Action";
import { MediaHistory } from "../../components/history/MediaHistory";
import { MusicPlayer } from "../../components/music/MusicPlayer";
import { MediaQueue } from "../../components/queue/MediaQueue";
import { Slider } from "../../components/Slider";
import { Alert, Button, Empty, PageHeader, Panel, TextField } from "../../components/ui";
import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { useResourceMutation } from "../../hooks/useResourceMutation";
import { api } from "../../lib/api";
export function Sounds() {
  const qc = useQueryClient();
  const change = useResourceMutation();
  const { data = [] } = useApi<Sound[]>("/sounds");
  const [search, setSearch] = useState("");
  const mutation = useMutation({
    mutationFn: async (files: File[]) => {
      let uploaded = 0;
      const failures: string[] = [];

      for (const file of files) {
        try {
          const body = new FormData();
          body.append("file", file, file.name);
          await api<Sound>("/sounds", "POST", body);
          uploaded++;
        } catch (error) {
          failures.push(`${file.name}: ${error instanceof Error ? error.message : String(error)}`);
        }
      }

      if (uploaded) await qc.invalidateQueries({ queryKey: ["/sounds"] });

      return {
        text: [uploaded ? `${uploaded} arquivo(s) enviado(s).` : "", ...failures]
          .filter(Boolean)
          .join(" "),
        error: failures.length > 0,
      };
    },
  });
  const form = useAppForm({
    defaultValues: { files: [] as File[] },
    validators: {
      onSubmit: z.object({
        files: z.array(z.custom<File>((value) => value instanceof File)).min(1),
      }),
    },
    onSubmit: async ({ value }) => {
      await mutation.mutateAsync(value.files);
      form.reset();
    },
  });
  const files = useSelector(form.store, (state) => state.values.files);
  const setFiles = (files: File[]) => {
    form.setFieldValue("files", files);
    mutation.reset();
  };

  const busy = mutation.isPending;
  const feedback = mutation.data;
  const upload = () => form.handleSubmit();

  const visible = data.filter((x) => x.name.toLowerCase().includes(search.toLowerCase()));

  return (
    <>
      <PageHeader title="Soundboard" />
      <div className="mb-4 flex flex-col gap-3 sm:flex-row sm:items-center">
        <TextField
          id="sounds-search"
          className="sm:flex-1"
          label="Pesquisar sons"
          placeholder="Digite o nome do som"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        <div className="flex gap-3">
          <label className="inline-flex min-h-10 flex-1 cursor-pointer items-center justify-center gap-2 rounded-lg bg-[#222e45] px-4 text-sm text-slate-200 hover:bg-[#2b3a57] sm:flex-none">
            <Upload size={16} /> Selecionar áudios
            <input
              type="file"
              multiple
              className="hidden"
              accept=".mp3,.ogg,.oga,.wav,.flac,.m4a,audio/mpeg,audio/ogg,audio/wav,audio/flac,audio/mp4"
              onChange={(e) => {
                setFiles(Array.from(e.target.files || []));

                e.target.value = "";
              }}
            />
          </label>
          <Button disabled={!files.length || busy} onClick={upload}>
            {busy ? "Enviando..." : `Enviar${files.length ? ` (${files.length})` : ""}`}
          </Button>
        </div>
      </div>
      <div
        className="mb-6 rounded-xl border border-dashed border-slate-600 bg-[#121b2a] p-5 text-center text-sm text-slate-400 transition-colors hover:border-indigo-400"
        onDragOver={(e) => e.preventDefault()}
        onDrop={(e) => {
          e.preventDefault();
          setFiles(Array.from(e.dataTransfer.files));
        }}
      >
        Arraste arquivos MP3, OGG, WAV, FLAC ou M4A para cá.
      </div>
      {feedback && (
        <div className="mb-6">
          <Alert tone={feedback.error ? "error" : "success"}>{feedback.text}</Alert>
        </div>
      )}
      <div className="grid items-start gap-6 xl:grid-cols-[minmax(0,1.35fr)_minmax(360px,0.9fr)]">
        <div className="min-w-0">
          {visible.length === 0 && <Empty>Nenhum som encontrado.</Empty>}
          <div className="grid grid-cols-[repeat(auto-fill,minmax(290px,1fr))] gap-4">
            {visible.map((x) => (
              <Panel as="div" className="flex min-w-0 flex-col gap-4" key={x.id}>
                <div className="flex items-start gap-3">
                  <div className="grid size-10 shrink-0 place-items-center rounded-lg bg-[#223252] text-indigo-300">
                    <AudioLines size={20} />
                  </div>
                  <div className="min-w-0">
                    <h2 className="truncate text-lg font-semibold text-slate-100">{x.name}</h2>
                    <p className="text-sm text-slate-400">
                      {(x.duration_ms / 1000).toFixed(1)}s · {(x.size_bytes / 1048576).toFixed(1)}{" "}
                      MB
                    </p>
                  </div>
                </div>
                <div className="flex flex-wrap items-center gap-3">
                  <Action label="Transmitir" path="/playback/play" body={{ soundId: x.id }} />
                  <audio
                    className="h-9 w-full min-w-0 flex-1"
                    controls
                    preload="none"
                    src={`/api/sounds/${x.id}/stream`}
                  >
                    <track kind="captions" />
                  </audio>
                </div>
                <label className="grid gap-2 text-sm text-slate-300">
                  Volume {x.volume}%
                  <Slider
                    min={0}
                    max={100}
                    defaultValue={x.volume}
                    onPointerUp={(event) =>
                      change.mutate(
                        {
                          path: `/sounds/${x.id}`,
                          method: "PATCH",
                          body: {
                            volume: Number(event.currentTarget.value),
                          },
                        },
                        { onError: (error) => alert(error.message) },
                      )
                    }
                    onKeyUp={(event) =>
                      change.mutate(
                        {
                          path: `/sounds/${x.id}`,
                          method: "PATCH",
                          body: {
                            volume: Number(event.currentTarget.value),
                          },
                        },
                        { onError: (error) => alert(error.message) },
                      )
                    }
                  />
                </label>
                <div className="mt-auto flex flex-wrap gap-2 border-t border-[#2c3749] pt-4">
                  <Button
                    variant="secondary"
                    onClick={async () => {
                      const name = prompt("Novo nome", x.name);
                      if (name) {
                        change.mutate(
                          { path: `/sounds/${x.id}`, method: "PATCH", body: { name } },
                          { onError: (error) => alert(error.message) },
                        );
                      }
                    }}
                  >
                    Renomear
                  </Button>
                  <Button
                    variant="danger"
                    onClick={async () => {
                      if (confirm(`Excluir ${x.name}?`)) {
                        try {
                          await change.mutateAsync({ path: `/sounds/${x.id}`, method: "DELETE" });
                        } catch (e) {
                          alert(String(e));
                        }
                      }
                    }}
                  >
                    Excluir
                  </Button>
                </div>
              </Panel>
            ))}
          </div>
          <div className="mt-6">
            <MediaHistory kind="sound" />
          </div>
        </div>
        <div className="grid min-w-0 gap-4 sm:gap-6">
          <MusicPlayer
            headingId="sounds-player-title"
            description="Acompanhe e controle a mídia reproduzida no canal do TeamSpeak."
          />
          <MediaQueue id="sounds-queue-title" />
        </div>
      </div>
    </>
  );
}
