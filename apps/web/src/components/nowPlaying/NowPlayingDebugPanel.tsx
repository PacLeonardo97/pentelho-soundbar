import { useQueryClient } from "@tanstack/react-query";
import { FlaskConical } from "lucide-react";
import { useEffect, useState } from "react";

import { queryKeys } from "../../lib/query-keys";
import { type NowPlayingMockScenario, nowPlayingMockScenarios } from "../../mocks/nowPlayingMock";
import { SelectField } from "../SelectField";
import { Panel, SectionHeading } from "../ui";

const labels: Record<NowPlayingMockScenario, string> = {
  idle: "Nenhuma mídia ativa",
  music: "Música em reprodução",
  sound: "Som em reprodução",
  video: "Vídeo em reprodução",
  loading: "Carregamento",
  error: "Erro na consulta",
  reconnecting: "Reconexão",
  switching: "Troca automática de mídia",
};

export function NowPlayingDebugPanel() {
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
    <Panel
      className="border-amber-800/70 bg-amber-950/10"
      aria-labelledby="now-playing-debug-title"
    >
      <SectionHeading
        id="now-playing-debug-title"
        title="Cenários de demonstração"
        description="Dados e mídia locais; nenhuma conexão Now Playing real é estabelecida."
      >
        <FlaskConical className="mt-1 shrink-0 text-amber-300" size={20} aria-hidden="true" />
      </SectionHeading>
      <SelectField
        label="Cenário simulado"
        value={scenario}
        disabled={busy}
        onChange={(event) => void selectScenario(event.target.value as NowPlayingMockScenario)}
        className="max-w-md"
      >
        {nowPlayingMockScenarios.map((value) => (
          <option key={value} value={value}>
            {labels[value]}
          </option>
        ))}
      </SelectField>
    </Panel>
  );
}
