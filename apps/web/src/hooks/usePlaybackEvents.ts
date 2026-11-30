import { useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";

import { DEBUG } from "../lib/api";
import { connectRealtime } from "../lib/realtime";
import { applyVideoEvent } from "../lib/video-events";

const VIDEO_MOCK_EVENT = "soundbot:video-mock";

export function usePlaybackEvents() {
  const client = useQueryClient();
  useEffect(() => connectRealtime(client), [client]);
  useEffect(() => {
    if (!DEBUG) return;

    const listener = (event: Event) => {
      const { type, payload } = (event as CustomEvent<{ type: string; payload: unknown }>).detail;
      applyVideoEvent(client, type, payload);
    };

    window.addEventListener(VIDEO_MOCK_EVENT, listener);

    return () => window.removeEventListener(VIDEO_MOCK_EVENT, listener);
  }, [client]);
}
