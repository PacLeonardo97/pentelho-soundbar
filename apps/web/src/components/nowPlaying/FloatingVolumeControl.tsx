import { Volume1, Volume2, VolumeX } from "lucide-react";
import {
  type FocusEvent as ReactFocusEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";

import { cx } from "../../lib/class-names";
import { Slider } from "../Slider";
import { Button } from "../ui";

function getVolumeIcon(volume: number, muted: boolean) {
  if (muted || volume === 0) return VolumeX;

  return volume < 50 ? Volume1 : Volume2;
}

export function FloatingVolumeControl({
  listening,
  volume,
  muted,
  onToggleMute,
  onVolumeChange,
  sliderId,
}: {
  listening: boolean;
  volume: number;
  muted: boolean;
  onToggleMute: () => void;
  onVolumeChange: (value: number) => void;
  sliderId?: string;
}) {
  const generatedId = useId();
  const inputId = sliderId ?? `floating-player-volume-${generatedId}`;
  const labelId = `${inputId}-label`;

  const containerRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const closeTimerRef = useRef<number | null>(null);
  const [open, setOpen] = useState(false);

  const VolumeIcon = getVolumeIcon(volume, muted);
  const effectiveOpen = listening && open;

  const cancelCloseTimer = () => {
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
  };

  useEffect(() => cancelCloseTimer, []);

  useEffect(() => {
    if (!effectiveOpen) return;

    const handleOutsidePointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (target && containerRef.current && !containerRef.current.contains(target)) {
        setOpen(false);
      }
    };

    document.addEventListener("pointerdown", handleOutsidePointerDown);

    return () => {
      document.removeEventListener("pointerdown", handleOutsidePointerDown);
    };
  }, [effectiveOpen]);

  const handlePointerEnter = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!listening || event.pointerType === "touch") return;
    cancelCloseTimer();
    setOpen(true);
  };

  const handlePointerLeave = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.pointerType === "touch") return;
    cancelCloseTimer();
    closeTimerRef.current = window.setTimeout(() => {
      const active = document.activeElement;
      if (active && containerRef.current?.contains(active)) return;
      setOpen(false);
    }, 120);
  };

  const handleFocus = () => {
    if (!listening) return;
    cancelCloseTimer();
    setOpen(true);
  };

  const handleBlur = (event: ReactFocusEvent<HTMLDivElement>) => {
    const next = event.relatedTarget as Node | null;
    if (next && containerRef.current?.contains(next)) return;
    cancelCloseTimer();
    setOpen(false);
  };

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLElement>) => {
    if (event.key === "Escape" && effectiveOpen) {
      event.stopPropagation();
      setOpen(false);
      triggerRef.current?.focus();
    }
  };

  const handleTriggerPointerDown = (event: ReactPointerEvent<HTMLButtonElement>) => {
    if (listening && event.pointerType === "touch") {
      cancelCloseTimer();
      setOpen(true);
    }
  };

  return (
    <div
      ref={containerRef}
      data-testid="floating-volume-control"
      className="relative inline-flex shrink-0 items-center"
      onPointerEnter={handlePointerEnter}
      onPointerLeave={handlePointerLeave}
      onFocus={handleFocus}
      onBlur={handleBlur}
    >
      {effectiveOpen && (
        <div
          data-testid="floating-volume-popover"
          className="absolute bottom-full left-1/2 z-30 -translate-x-1/2 pb-2"
        >
          <div className="flex flex-col items-center gap-2 rounded-xl border border-[#344763] bg-[#141d2e] px-2.5 py-3 shadow-xl">
            <output
              htmlFor={inputId}
              className="text-[11px] font-medium text-slate-200 tabular-nums"
            >
              {muted ? "Mudo" : `${volume}%`}
            </output>
            <div className="relative flex h-32 w-6 items-center justify-center">
              <label id={labelId} htmlFor={inputId} className="sr-only">
                Volume local
              </label>
              <Slider
                id={inputId}
                aria-labelledby={labelId}
                aria-orientation="vertical"
                aria-valuetext={muted ? "Mudo" : `${volume}%`}
                min={0}
                max={100}
                value={volume}
                disabled={!listening}
                onKeyDown={handleKeyDown}
                onChange={(event) => onVolumeChange(event.currentTarget.valueAsNumber)}
                className={cx(
                  "absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 -rotate-90 shrink-0",
                )}
                style={{ width: "128px", minWidth: "128px" }}
              />
            </div>
          </div>
        </div>
      )}

      <Button
        ref={triggerRef}
        type="button"
        variant="subtle"
        icon
        className="size-8 shrink-0"
        disabled={!listening}
        aria-label={muted ? "Desmutar áudio local" : "Mutar áudio local"}
        aria-pressed={muted}
        aria-expanded={effectiveOpen}
        title={muted ? "Desmutar" : `Volume local (${volume}%) — clique para mutar`}
        onPointerDown={handleTriggerPointerDown}
        onKeyDown={handleKeyDown}
        onClick={onToggleMute}
      >
        <VolumeIcon size={16} />
      </Button>
    </div>
  );
}
