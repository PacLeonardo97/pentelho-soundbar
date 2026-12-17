import { useQuery } from "@tanstack/react-query";
import { Radio } from "lucide-react";

import { nowPlayingQueryOptions } from "../../features/now-playing/queries";
import { useFloatingPlayerStore } from "../../state/floating-player";
import { Button } from "../ui";

/**
 * Header restore button — rendered ONLY when an active media session exists AND the
 * user explicitly closed the floating player for that session. Completely hidden in idle.
 */
export function FloatingPlayerHeaderTrigger() {
  const { data: snapshot } = useQuery(nowPlayingQueryOptions());
  const dismissedSessionId = useFloatingPlayerStore((s) => s.dismissedSessionId);
  const restoreSession = useFloatingPlayerStore((s) => s.restoreSession);

  if (!snapshot?.active || !snapshot.sessionId || dismissedSessionId !== snapshot.sessionId) {
    return null;
  }

  return (
    <Button
      type="button"
      variant="secondary"
      className="h-8 gap-2 px-2.5 text-xs"
      aria-label="Restaurar player flutuante"
      onClick={restoreSession}
    >
      <span className="size-2 rounded-full bg-emerald-400 motion-safe:animate-pulse" />
      <Radio size={14} aria-hidden="true" />
      <span className="max-w-36 truncate">{snapshot.title ?? "Agora tocando"}</span>
    </Button>
  );
}
