import { useEffect, useRef, useState } from "react";

import { Button, Slider } from "../../components/ui";
import { claimPreview, releasePreview } from "./local-preview";

export function SoundPreview({ source, volume }: { source: string | File; volume: number }) {
  const ref = useRef<HTMLAudioElement>(null);
  const stop = useRef(() => ref.current?.pause()).current;
  const [active, setActive] = useState(false);
  const [position, setPosition] = useState(0);
  const [duration, setDuration] = useState(0);
  const [error, setError] = useState(false);

  useEffect(() => {
    const audio = ref.current;
    if (!audio) return;

    const url = typeof source === "string" ? source : URL.createObjectURL(source);
    audio.src = url;

    return () => {
      audio.pause();
      releasePreview(stop);
      audio.removeAttribute("src");
      audio.load();
      if (typeof source !== "string") URL.revokeObjectURL(url);
    };
  }, [source, stop]);

  useEffect(() => {
    if (ref.current) ref.current.volume = volume / 100;
  }, [volume]);

  return (
    <div className="flex items-center gap-2">
      <audio
        ref={ref}
        preload="metadata"
        onPlay={() => setActive(true)}
        onPause={() => setActive(false)}
        onEnded={() => setActive(false)}
        onTimeUpdate={(event) => setPosition(event.currentTarget.currentTime)}
        onLoadedMetadata={(event) => setDuration(event.currentTarget.duration)}
      >
        <track kind="captions" />
      </audio>
      <Button
        type="button"
        variant="secondary"
        onClick={() => {
          const audio = ref.current;
          if (!audio) return;
          if (!audio.paused) {
            audio.pause();

            return;
          }

          claimPreview(stop);
          setError(false);
          void audio.play().catch((cause: unknown) => {
            if (!(cause instanceof DOMException && cause.name === "AbortError")) setError(true);
          });
        }}
      >
        {active ? "Pausar" : "Reproduzir prévia"}
      </Button>
      <Slider
        aria-label="Progresso da prévia"
        min={0}
        max={duration || 1}
        step={0.1}
        value={position}
        disabled={!duration}
        onChange={(event) => {
          if (ref.current) ref.current.currentTime = event.currentTarget.valueAsNumber;
        }}
      />
      {error && <span role="alert">Não foi possível reproduzir o áudio.</span>}
    </div>
  );
}
