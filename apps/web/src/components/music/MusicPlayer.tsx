import {
  ListMusic,
  Pause,
  Play,
  RotateCw,
  Shuffle,
  SkipBack,
  SkipForward,
  Square,
} from "lucide-react";

import { useMusicPlayer } from "../../hooks/useMusicPlayer";
import { cx } from "../../lib/class-names";
import { Button, CountBadge, Panel, SectionHeading } from "../ui";
import { muted } from "../ui-styles";
import { MiniRow } from "./MiniRow";
import { MusicElapsed, MusicSeek, MusicVolume } from "./MusicControls";

const ctrl = "px-1.5 text-[13px]";

export function MusicPlayer() {
  const model = useMusicPlayer();
  const current = model.status?.current;

  return (
    <Panel aria-labelledby="music-player-title">
      <SectionHeading
        id="music-player-title"
        title="Reprodução"
        description="Controle o áudio transmitido no canal do TeamSpeak."
      >
        <span
          className={cx(
            "mt-2 size-2.5 shrink-0 rounded-full",
            current ? "bg-blue-400" : "bg-slate-600",
          )}
          aria-label={current ? "Reproduzindo" : "Parado"}
        />
      </SectionHeading>
      <div className="mb-5 flex items-center gap-4 rounded-xl border border-[#344763] bg-[#1c2940] p-4">
        <div className="grid size-11 shrink-0 place-items-center rounded-xl bg-blue-600 text-white">
          <ListMusic size={23} />
        </div>
        <div className="grid min-w-0 gap-0.5">
          <span className="text-[10px] font-extrabold tracking-[0.12em] text-indigo-300">
            TOCANDO AGORA
          </span>
          <strong className="truncate text-[17px] text-slate-50">
            {current?.title || "Nenhuma música tocando"}
          </strong>
          <small className="text-slate-400">
            {current ? <MusicElapsed current={current} /> : "Adicione uma faixa para começar"}
          </small>
        </div>
      </div>
      <div className="grid grid-cols-3 gap-2 sm:grid-cols-5">
        <Button
          variant="secondary"
          className={ctrl}
          disabled={!current}
          onClick={() => void model.control("previous")}
        >
          <SkipBack size={16} /> Anterior
        </Button>
        <Button
          variant="secondary"
          className={ctrl}
          disabled={!current || Boolean(model.status?.paused)}
          onClick={() => void model.control("pause")}
        >
          <Pause size={16} /> Pausar
        </Button>
        <Button
          variant="secondary"
          className={ctrl}
          disabled={!current || !model.status?.paused}
          onClick={() => void model.control("resume")}
        >
          <Play size={16} /> Retomar
        </Button>
        <Button
          variant="secondary"
          className={ctrl}
          disabled={!current}
          onClick={() => void model.control("skip")}
        >
          <SkipForward size={16} /> Pular
        </Button>
        <Button
          variant="secondary"
          className={ctrl}
          disabled={!current}
          onClick={() => void model.control("stop")}
        >
          <Square size={14} /> Parar
        </Button>
      </div>
      <div className="mb-5 mt-3 flex flex-wrap gap-2">
        <Button
          variant="subtle"
          disabled={model.queue.length < 2}
          onClick={() => void model.control("shuffle")}
        >
          <Shuffle size={16} /> Embaralhar
        </Button>
        <Button variant="subtle" onClick={() => void model.control("repeat")}>
          <RotateCw size={16} /> Repetição:{" "}
          {model.status?.repeat === "one"
            ? "uma"
            : model.status?.repeat === "all"
              ? "todas"
              : "desligada"}
        </Button>
      </div>
      <div className="grid gap-5 border-y border-[#2d3b50] py-5 sm:grid-cols-[minmax(0,1fr)_minmax(130px,165px)]">
        <MusicVolume commit={model.commitMusicVolume} />
        <MusicSeek enabled={Boolean(current)} seek={model.seek} />
      </div>
      <div className="pt-5">
        <div className="mb-2 flex items-center justify-between gap-4">
          <h3 className="text-base font-semibold text-slate-100">Fila</h3>
          <CountBadge value={model.queue.length} />
        </div>
        {model.queue.length === 0 ? (
          <p className={muted}>A fila está vazia.</p>
        ) : (
          <div className="max-h-72 overflow-auto">
            {model.queue.map((item, index) => (
              <MiniRow
                key={item.id}
                title={`${index + 1}. ${item.title}`}
                subtitle={item.musicId ? "Música" : "Som local"}
              />
            ))}
          </div>
        )}
      </div>
    </Panel>
  );
}
