import { Headphones, Pause, Play, Volume1, Volume2, VolumeX } from "lucide-react";
import { useId } from "react";

import type { LocalPlaybackState } from "../../features/now-playing/useNowPlayingPlayback";
import { cx } from "../../lib/class-names";
import { Slider } from "../Slider";
import { FieldHelp } from "../Tooltip";
import { Alert, Button, Panel, SectionHeading } from "../ui";

interface LocalListenControlsProps {
  active: boolean;
  supported: boolean;
  listening: boolean;
  onListeningChange: (listening: boolean) => void;
  volume: number;
  muted: boolean;
  onVolumeChange: (volume: number) => void;
  onToggleMute: () => void;
  playbackState: LocalPlaybackState;
  playbackMessage: string | null;
  onRetry: () => void;
}

const playbackLabels: Record<LocalPlaybackState, string> = {
  idle: "Escuta local desativada",
  connecting: "Conectando à transmissão local",
  playing: "Escuta local ativa",
  buffering: "Carregando transmissão local",
  blocked: "Reprodução automática bloqueada",
  error: "Falha na escuta local",
};

export function LocalListenControls({
  active,
  supported,
  listening,
  onListeningChange,
  volume,
  muted,
  onVolumeChange,
  onToggleMute,
  playbackState,
  playbackMessage,
  onRetry,
}: LocalListenControlsProps) {
  const volumeLabelId = useId();
  const disabled = !active || !supported;
  const VolumeIcon = muted || volume === 0 ? VolumeX : volume < 50 ? Volume1 : Volume2;

  return (
    <Panel aria-labelledby="local-listen-title">
      <SectionHeading
        id="local-listen-title"
        title="Escuta local"
        description="Reproduza a mídia atual neste navegador sem controlar o bot."
      >
        <FieldHelp
          label="escuta local"
          text="Volume e mute afetam somente este navegador. Nenhum comando é enviado ao TeamSpeak."
          align="end"
        />
      </SectionHeading>

      <div className="flex flex-wrap items-center gap-3">
        <Button
          type="button"
          variant={listening ? "secondary" : "primary"}
          disabled={disabled}
          aria-pressed={listening}
          onClick={() => onListeningChange(!listening)}
        >
          {listening ? <Pause size={17} /> : <Play size={17} />}
          {listening ? "Parar escuta" : "Ouvir localmente"}
        </Button>
        <Button
          type="button"
          variant="subtle"
          icon
          disabled={!listening}
          aria-label={muted ? "Desmutar áudio local" : "Mutar áudio local"}
          aria-pressed={muted}
          title={muted ? "Desmutar" : "Mutar"}
          onClick={onToggleMute}
        >
          <VolumeIcon size={19} />
        </Button>
        <span
          className={cx(
            "flex items-center gap-2 text-sm",
            listening ? "text-slate-300" : "text-slate-500",
          )}
          role="status"
        >
          <Headphones size={16} aria-hidden="true" />
          {disabled && !active ? "Aguardando uma mídia ativa" : playbackLabels[playbackState]}
        </span>
      </div>

      <div className="mt-5 grid gap-2">
        <div className="flex items-center justify-between gap-4">
          <label id={volumeLabelId} htmlFor="now-playing-volume" className="text-sm text-slate-300">
            Volume local
          </label>
          <output
            htmlFor="now-playing-volume"
            className="text-sm font-semibold text-slate-200 tabular-nums"
          >
            {muted ? "Mudo" : `${volume}%`}
          </output>
        </div>
        <Slider
          id="now-playing-volume"
          aria-labelledby={volumeLabelId}
          min={0}
          max={100}
          value={volume}
          disabled={!listening}
          onChange={(event) => onVolumeChange(event.currentTarget.valueAsNumber)}
        />
      </div>

      {playbackMessage && (
        <div className="mt-4">
          <Alert tone={playbackState === "playing" ? "success" : "error"}>
            <div className="flex flex-wrap items-center justify-between gap-3">
              <span>{playbackMessage}</span>
              {(playbackState === "blocked" || playbackState === "error") && listening && (
                <Button type="button" variant="secondary" onClick={onRetry}>
                  {playbackState === "blocked" ? "Continuar" : "Tentar reconectar"}
                </Button>
              )}
            </div>
          </Alert>
        </div>
      )}
    </Panel>
  );
}
