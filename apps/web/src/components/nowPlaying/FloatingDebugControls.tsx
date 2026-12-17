import { useQueryClient } from "@tanstack/react-query";
import { FlaskConical } from "lucide-react";
import { useEffect, useState } from "react";

import { queryKeys } from "../../lib/query-keys";
import { type NowPlayingMockScenario, nowPlayingMockScenarios } from "../../mocks/nowPlayingMock";
import { SelectField } from "../SelectField";

const labels: Record<NowPlayingMockScenario, string> = {
  idle: "Debug: Sem mídia",
  music: "Debug: Música",
  sound: "Debug: Som",
  video: "Debug: Vídeo",
  loading: "Debug: Carregando",
  error: "Debug: Erro",
  reconnecting: "Debug: Reconectando",
  switching: "Debug: Troca automática",
};

/**
 * Isolated DEBUG=true scenario switcher for the global FloatingMediaPlayer.
 * Never rendered when DEBUG is false or in production builds.
 */
export function FloatingDebugControls() {
  const client = useQueryClient();
  const [scenario, setScenario] = useState<NowPlayingMockScenario>("music");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let active = true;
    void import("../../mocks/nowPlayingMock").then((mock) => {
      if (active) setScenario(mock.getNowPlayingMockScenario());
    });

    return () => {
      active = false;
    };
  }, []);

  async function selectScenario(next: NowPlayingMockScenario) {
    setBusy(true);
    setScenario(next);

    const mock = await import("../../mocks/nowPlayingMock");
    mock.setNowPlayingMockScenario(next);
    await client.resetQueries({ queryKey: queryKeys.nowPlaying });
    setScenario(mock.getNowPlayingMockScenario());
    setBusy(false);
  }

  return (
    <div className="flex items-center gap-1.5">
      <FlaskConical size={14} className="shrink-0 text-amber-400" aria-hidden="true" />
      <SelectField
        label="Cenário Now Playing (DEBUG)"
        value={scenario}
        disabled={busy}
        onChange={(event) => void selectScenario(event.target.value as NowPlayingMockScenario)}
        className="w-44"
      >
        {nowPlayingMockScenarios.map((value) => (
          <option key={value} value={value}>
            {labels[value]}
          </option>
        ))}
      </SelectField>
    </div>
  );
}
