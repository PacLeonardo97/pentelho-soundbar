import type { MediaTarget, Sound } from "@soundbot/shared";
import { useMutation } from "@tanstack/react-query";
import { useState } from "react";

import { MediaHistory } from "../../components/history/MediaHistory";
import { MusicPlayer } from "../../components/music/MusicPlayer";
import { MediaQueue } from "../../components/queue/MediaQueue";
import { Button, ConfirmDialog, Empty, PageHeader, Tabs, TextField } from "../../components/ui";
import { useApi } from "../../hooks/useApi";
import { useResourceMutation } from "../../hooks/useResourceMutation";
import { audioTargetTabs, mediaTargetLabel } from "../../lib/media-target";
import { SoundFormModal } from "./SoundFormModal";
import { SoundTable } from "./SoundTable";
export function Sounds() {
  const change = useResourceMutation();
  const [target, setTarget] = useState<MediaTarget>("teamspeak");
  const { data = [] } = useApi<Sound[]>(`/sounds?target=${target}`);
  const [search, setSearch] = useState("");
  const [soundToDelete, setSoundToDelete] = useState<Sound | null>(null);

  const [editor, setEditor] = useState<Sound | "upload" | null>(null);

  const deleteSound = useMutation({
    mutationFn: (soundId: Sound["id"]) =>
      change.mutateAsync({
        path: `/sounds/${soundId}`,
        method: "DELETE",
      }),

    onSuccess: () => {
      setSoundToDelete(null);
    },
  });

  const visible = data.filter((x) => x.name.toLowerCase().includes(search.toLowerCase()));

  return (
    <>
      <PageHeader
        title="Sons"
        description="Envie um áudio, ouça uma prévia no navegador ou toque o som no destino escolhido."
      />
      <Tabs
        value={target}
        items={audioTargetTabs("sounds")}
        onChange={setTarget}
        label="Destino de reprodução de sons"
      />
      <div id={`sounds-panel-${target}`} role="tabpanel" aria-labelledby={`sounds-tab-${target}`}>
        <div className="mb-4 flex flex-col gap-3 sm:flex-row sm:items-center">
          <TextField
            id="sounds-search"
            className="sm:flex-1"
            label="Pesquisar sons"
            placeholder="Digite o nome do som"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
          <Button onClick={() => setEditor("upload")}>Enviar som</Button>
        </div>
        {editor && (
          <SoundFormModal
            sound={editor === "upload" ? undefined : editor}
            onClose={() => setEditor(null)}
          />
        )}
        <div className="grid items-start gap-6 xl:grid-cols-[minmax(0,1.35fr)_minmax(360px,0.9fr)]">
          <div className="min-w-0">
            {visible.length === 0 && (
              <Empty>
                {search
                  ? "Nenhum som corresponde à busca. Tente outro nome."
                  : "Envie um som para começar. Você pode ouvi-lo antes de tocar no canal."}
              </Empty>
            )}
            {visible.length > 0 && (
              <SoundTable
                sounds={visible}
                target={target}
                onEdit={setEditor}
                onDelete={(sound) => {
                  deleteSound.reset();
                  setSoundToDelete(sound);
                }}
              />
            )}
            <div className="mt-6">
              <MediaHistory kind="sound" target={target} />
            </div>
          </div>
          <div className="grid min-w-0 gap-4 sm:gap-6">
            <MusicPlayer
              headingId="sounds-player-title"
              target={target}
              volumeMode="sound"
              description={`Acompanhe e controle a mídia reproduzida em ${mediaTargetLabel(target)}.`}
            />
            <MediaQueue id="sounds-queue-title" target={target} />
          </div>
        </div>
      </div>
      <ConfirmDialog
        open={soundToDelete !== null}
        title="Excluir som?"
        description={
          <>
            O som <strong className="text-slate-100">{soundToDelete?.name}</strong> será removido
            permanentemente da biblioteca.
          </>
        }
        variant="danger"
        confirmLabel="Excluir som"
        pending={deleteSound.isPending}
        error={deleteSound.error?.message}
        onCancel={() => {
          setSoundToDelete(null);
          deleteSound.reset();
        }}
        onConfirm={() => {
          if (soundToDelete) {
            deleteSound.mutate(soundToDelete.id);
          }
        }}
      />
    </>
  );
}
