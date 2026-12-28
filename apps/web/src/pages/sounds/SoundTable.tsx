import type { MediaTarget, Sound } from "@soundbot/shared";
import { Headphones, Pencil, Radio, Trash2 } from "lucide-react";
import { Fragment, useState } from "react";

import { Alert, Button, Slider } from "../../components/ui";
import { useResourceMutation } from "../../hooks/useResourceMutation";
import { SoundPreview } from "./SoundPreview";

function SoundVolume({ sound, target }: { sound: Sound; target: MediaTarget }) {
  const [draft, setDraft] = useState<number>();
  const change = useResourceMutation();
  const commit = (value: number) => {
    if (value === sound.volume || change.isPending) return;
    change.mutate(
      { path: `/sounds/${sound.id}`, method: "PATCH", body: { volume: value, target } },
      { onSettled: () => setDraft(undefined) },
    );
  };

  return (
    <div className="min-w-24 flex gap-2">
      <Slider
        aria-label={`Volume de ${sound.name}`}
        value={draft ?? sound.volume}
        disabled={change.isPending}
        onChange={(event) => setDraft(event.currentTarget.valueAsNumber)}
        onPointerUp={(event) => commit(event.currentTarget.valueAsNumber)}
        onKeyUp={(event) => commit(event.currentTarget.valueAsNumber)}
        onBlur={(event) => commit(event.currentTarget.valueAsNumber)}
      />
      <span>{draft ?? sound.volume}%</span>
      {change.error && <Alert tone="error">{change.error.message}</Alert>}
    </div>
  );
}

export function SoundTable({
  sounds,
  target = "teamspeak",
  onEdit,
  onDelete,
}: {
  sounds: Sound[];
  target?: MediaTarget;
  onEdit: (sound: Sound) => void;
  onDelete: (sound: Sound) => void;
}) {
  const [previewId, setPreviewId] = useState<Sound["id"]>();
  const play = useResourceMutation();

  return (
    <div className="overflow-x-auto">
      {play.error && <Alert tone="error">{play.error.message}</Alert>}
      <table className="w-full text-left text-sm">
        <thead>
          <tr>
            {["Nome", "Duração", "Tamanho", "Volume", "Ações"].map((label) => (
              <th className="p-2" scope="col" key={label}>
                {label}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {sounds.map((sound) => (
            <Fragment key={sound.id}>
              <tr className="border-t border-slate-700">
                <th scope="row" className="p-2 font-medium">
                  {sound.name}
                </th>
                <td className="p-2 tabular-nums">
                  {sound.duration_ms === null ? "—" : `${(sound.duration_ms / 1000).toFixed(1)} s`}
                </td>
                <td className="whitespace-nowrap p-2 tabular-nums">
                  {sound.size_bytes >= 1048576
                    ? `${(sound.size_bytes / 1048576).toFixed(1)} MB`
                    : `${Math.ceil(sound.size_bytes / 1024)} KB`}
                </td>
                <td className="p-2">
                  <SoundVolume key={`${sound.id}-${target}`} sound={sound} target={target} />
                </td>
                <td className="p-2">
                  <div className="flex gap-1">
                    <Button
                      variant="secondary"
                      icon
                      title="Prévia"
                      aria-label={`Prévia de ${sound.name}`}
                      aria-expanded={previewId === sound.id}
                      onClick={() => setPreviewId(previewId === sound.id ? undefined : sound.id)}
                    >
                      <Headphones size={16} />
                    </Button>
                    <Button
                      variant="secondary"
                      icon
                      title="Transmitir"
                      aria-label={`Transmitir ${sound.name}`}
                      disabled={play.isPending}
                      onClick={() =>
                        play.mutate({
                          path: "/playback/play",
                          method: "POST",
                          body: { soundId: sound.id, target },
                        })
                      }
                    >
                      <Radio size={16} />
                    </Button>
                    <Button
                      variant="secondary"
                      icon
                      title="Editar"
                      aria-label={`Editar ${sound.name}`}
                      onClick={() => onEdit(sound)}
                    >
                      <Pencil size={16} />
                    </Button>
                    <Button
                      variant="danger"
                      icon
                      title="Excluir"
                      aria-label={`Excluir ${sound.name}`}
                      onClick={() => onDelete(sound)}
                    >
                      <Trash2 size={16} />
                    </Button>
                  </div>
                </td>
              </tr>
              {previewId === sound.id && (
                <tr>
                  <td colSpan={5} className="p-2">
                    <SoundPreview source={`/api/sounds/${sound.id}/stream`} volume={sound.volume} />
                  </td>
                </tr>
              )}
            </Fragment>
          ))}
        </tbody>
      </table>
    </div>
  );
}
