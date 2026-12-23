import { useEffect, useRef, useState } from "react";

import { Alert, Button, TextField } from "../../components/ui";
import { claimPreview, releasePreview } from "./local-preview";

export type AudioRange = { start: number; end: number };
type Boundary = keyof AudioRange;

const columns = 160;

function peaksFor(buffer: AudioBuffer) {
  const peaks = new Array<number>(columns).fill(0);

  for (let channel = 0; channel < buffer.numberOfChannels; channel++) {
    const pcm = buffer.getChannelData(channel);

    for (let i = 0; i < pcm.length; i++) {
      const bin = Math.floor((i * columns) / pcm.length);
      peaks[bin] = Math.max(peaks[bin] ?? 0, Math.abs(pcm[i] ?? 0));
    }
  }

  return peaks;
}

export function AudioTrimmer({
  file,
  volume,
  range,
  onChange,
}: {
  file: File;
  volume: number;
  range?: AudioRange;
  onChange: (range: AudioRange | undefined) => void;
}) {
  const media = useRef<{ context: AudioContext; buffer: AudioBuffer } | null>(null);
  const stopRef = useRef<(() => void) | undefined>(undefined);
  const bounds = useRef<HTMLDivElement>(null);
  const [wave, setWave] = useState<{ duration: number; peaks: number[] }>();
  const [error, setError] = useState("");
  const [progress, setProgress] = useState<number>();
  const gainRef = useRef<GainNode | null>(null);

  useEffect(() => {
    let disposed = false;
    let context: AudioContext | undefined;
    void (async () => {
      try {
        context = new AudioContext();

        const bytes = await file.arrayBuffer();
        if (disposed) return;

        const buffer = await context.decodeAudioData(bytes);
        if (disposed) return;

        const duration = Math.floor(buffer.duration * 1000);
        if (!duration) throw new Error("Áudio sem duração");
        media.current = { context, buffer };
        setWave({ duration, peaks: peaksFor(buffer) });
      } catch {
        if (!disposed) setError("O navegador não conseguiu decodificar este áudio para recorte.");
      }
    })();

    return () => {
      disposed = true;
      stopRef.current?.();
      media.current = null;
      if (context) void context.close();
    };
  }, [file]);

  useEffect(() => {
    if (gainRef.current) gainRef.current.gain.value = volume / 100;
  }, [volume]);

  if (!wave)
    return error ? (
      <Alert tone="error">{error} Você pode enviar o arquivo completo.</Alert>
    ) : (
      <p>Carregando forma de onda…</p>
    );

  const { duration, peaks } = wave;
  const selection = range ?? { start: 0, end: duration };
  const percentage = (value: number) => (value / duration) * 100;
  const update = (edge: Boundary, value: number) => {
    if (!Number.isFinite(value)) return;

    const min = edge === "start" ? 0 : selection.start + 1;
    const max = edge === "start" ? selection.end - 1 : duration;
    stopRef.current?.();
    onChange({ ...selection, [edge]: Math.max(min, Math.min(max, Math.round(value))) });
  };

  const play = () => {
    if (stopRef.current) {
      stopRef.current();

      return;
    }

    const current = media.current;
    if (!current) return;

    const { context, buffer } = current;
    const source = context.createBufferSource();
    const gain = context.createGain();
    gain.gain.value = volume / 100;
    gainRef.current = gain;
    source.buffer = buffer;
    source.connect(gain).connect(context.destination);

    let frame = 0;
    const stop = () => {
      releasePreview(stop);
      stopRef.current = undefined;
      gainRef.current = null;
      cancelAnimationFrame(frame);
      source.onended = null;
      source.disconnect();
      gain.disconnect();
      source.stop();
      setProgress(undefined);
    };

    claimPreview(stop);
    stopRef.current = stop;
    source.onended = stop;

    const started = context.currentTime;
    source.start(started, selection.start / 1000, (selection.end - selection.start) / 1000);
    void context.resume().catch(() => {
      if (stopRef.current === stop) {
        stop();
        setError("Não foi possível reproduzir o trecho.");
      }
    });

    const tick = () => {
      setProgress(
        Math.min(selection.end, selection.start + (context.currentTime - started) * 1000),
      );
      frame = requestAnimationFrame(tick);
    };

    tick();
  };

  return (
    <div className="grid gap-3">
      <div ref={bounds} className="relative mx-3 h-24 bg-slate-950">
        <svg
          aria-hidden="true"
          viewBox={`0 0 ${columns} 100`}
          preserveAspectRatio="none"
          className="h-full w-full text-blue-400"
        >
          {peaks.map((peak, index) => {
            const height = Math.max(1, peak * 90);

            return (
              <rect
                key={index}
                x={index}
                y={(100 - height) / 2}
                width={0.7}
                height={height}
                fill="currentColor"
              />
            );
          })}
          <rect
            width={(selection.start / duration) * columns}
            height={100}
            fill="black"
            opacity={0.65}
          />
          <rect
            x={(selection.end / duration) * columns}
            width={((duration - selection.end) / duration) * columns}
            height={100}
            fill="black"
            opacity={0.65}
          />
          {progress !== undefined && (
            <line
              x1={(progress / duration) * columns}
              x2={(progress / duration) * columns}
              y1={0}
              y2={100}
              stroke="white"
              strokeWidth={0.5}
            />
          )}
        </svg>
        {(["start", "end"] as const).map((edge) => (
          <Button
            key={edge}
            type="button"
            icon
            variant="secondary"
            aria-label={edge === "start" ? "Marcador de início" : "Marcador de fim"}
            className="absolute inset-y-0 h-full w-5 -translate-x-1/2 touch-none rounded-sm border-blue-400"
            style={{ left: `${percentage(selection[edge])}%` }}
            onPointerDown={(event) => event.currentTarget.setPointerCapture(event.pointerId)}
            onPointerMove={(event) => {
              if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;

              const box = bounds.current?.getBoundingClientRect();
              if (box?.width) update(edge, ((event.clientX - box.left) / box.width) * duration);
            }}
            onKeyDown={(event) => {
              const direction = { ArrowLeft: -1, ArrowDown: -1, ArrowRight: 1, ArrowUp: 1 }[
                event.key
              ];
              if (direction === undefined) return;
              event.preventDefault();
              update(edge, selection[edge] + direction * (event.shiftKey ? 100 : 1));
            }}
          >
            {edge === "start" ? "[" : "]"}
          </Button>
        ))}
      </div>
      <div className="grid grid-cols-2 gap-2">
        {(["start", "end"] as const).map((edge) => (
          <TextField
            key={edge}
            type="number"
            step={1}
            min={0}
            max={duration}
            label={edge === "start" ? "Início (ms)" : "Fim (ms)"}
            value={selection[edge]}
            onChange={(event) => update(edge, event.currentTarget.valueAsNumber)}
          />
        ))}
      </div>
      <p className="text-sm tabular-nums">
        Original: {(duration / 1000).toFixed(3)} s · Seleção:{" "}
        {((selection.end - selection.start) / 1000).toFixed(3)} s
      </p>
      <div className="flex flex-wrap gap-2">
        <Button type="button" variant="secondary" onClick={play}>
          {progress === undefined ? "Reproduzir trecho" : "Pausar"}
        </Button>
        <Button
          type="button"
          variant="secondary"
          disabled={!range}
          onClick={() => {
            stopRef.current?.();
            onChange(undefined);
          }}
        >
          Restaurar intervalo
        </Button>
      </div>
      {error && <Alert tone="error">{error}</Alert>}
    </div>
  );
}
