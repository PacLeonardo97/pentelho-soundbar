import { useQuery } from "@tanstack/react-query";
import {
  CheckCircle2,
  Cpu,
  FlaskConical,
  ListChecks,
  Package,
  Settings2,
  Sliders,
} from "lucide-react";
import { useState } from "react";
import { useSearchParams } from "react-router-dom";

import {
  PageHeader,
  Panel,
  SectionHeading,
  StatusBadge,
  type TabItem,
  Tabs,
} from "../../components/ui";
import {
  VoiceEngineProviders,
  VoiceEngineSessions,
  VoiceEngineTestLab,
} from "../../components/voiceTriggers/VoiceEnginePanel";
import { VoiceHistory } from "../../components/voiceTriggers/VoiceHistory";
import { VoiceLiveDiagnostic } from "../../components/voiceTriggers/VoiceLiveDiagnostic";
import { VoiceModelsSection } from "../../components/voiceTriggers/VoiceModelsSection";
import { VoiceStatus } from "../../components/voiceTriggers/VoiceOverview";
import { VoiceSettings } from "../../components/voiceTriggers/VoiceSettings";
import { VoiceSimulator } from "../../components/voiceTriggers/VoiceSimulator";
import { VoiceTriggerList } from "../../components/voiceTriggers/VoiceTriggerList";
import { VoiceTriggerModal } from "../../components/voiceTriggers/VoiceTriggerModal";
import { cx } from "../../lib/class-names";
import { resourceOptions } from "../../lib/query-options";
import type { VoiceEngineProviderHealth, VoiceTrigger } from "../../types/voiceTriggers";

type VoiceTab = "overview" | "triggers" | "providers" | "models" | "lab";

const tabItems: TabItem<VoiceTab>[] = [
  {
    value: "overview",
    id: "voice-tab-overview",
    panelId: "voice-panel-overview",
    label: (
      <>
        <Settings2 size={15} />
        Visão geral e configuração
      </>
    ),
  },
  {
    value: "triggers",
    id: "voice-tab-triggers",
    panelId: "voice-panel-triggers",
    label: (
      <>
        <ListChecks size={15} />
        Comandos e histórico
      </>
    ),
  },
  {
    value: "providers",
    id: "voice-tab-providers",
    panelId: "voice-panel-providers",
    label: (
      <>
        <Cpu size={15} />
        Serviços de voz
      </>
    ),
  },
  {
    value: "models",
    id: "voice-tab-models",
    panelId: "voice-panel-models",
    label: (
      <>
        <Package size={15} />
        Modelos
      </>
    ),
  },
  {
    value: "lab",
    id: "voice-tab-lab",
    panelId: "voice-panel-lab",
    label: (
      <>
        <FlaskConical size={15} />
        Testes e sessões
      </>
    ),
  },
];

function isVoiceTab(value: string | null): value is VoiceTab {
  return (
    value === "overview" ||
    value === "triggers" ||
    value === "providers" ||
    value === "models" ||
    value === "lab"
  );
}

function VoiceSetupChecklist({ onOpenTab }: { onOpenTab: (tab: VoiceTab) => void }) {
  const { data: providers } = useQuery({
    ...resourceOptions<VoiceEngineProviderHealth[]>("/voice-triggers/engine/providers"),
    refetchInterval: 30_000,
  });

  const isCategoryReady = (cat: VoiceEngineProviderHealth["category"]) =>
    Boolean(
      providers?.some(
        (p) => p.category === cat && (p.state === "operational" || p.state === "configured"),
      ),
    );

  const steps = [
    {
      label: "1. Detecção de voz",
      ready: isCategoryReady("vad"),
      hint: "Identifica quando alguém começa a falar.",
    },
    {
      label: "2. Palavra de ativação",
      ready: isCategoryReady("kws"),
      hint: "Identifica a palavra que chama o bot.",
    },
    {
      label: "3. Reconhecimento de fala",
      ready: isCategoryReady("stt"),
      hint: "Converte o comando falado em texto.",
    },
    {
      label: "4. Texto para fala",
      ready: isCategoryReady("tts"),
      hint: "Permite ao bot responder em voz alta.",
    },
  ];

  return (
    <Panel aria-labelledby="voice-checklist-title">
      <SectionHeading
        id="voice-checklist-title"
        title="O que precisa estar pronto"
        description="Veja como o bot escuta, entende e responde no canal."
      />
      <ul className="grid gap-3 sm:grid-cols-2">
        {steps.map((step) => (
          <li
            key={step.label}
            className="flex items-start gap-2.5 rounded-lg border border-[#2c3749] bg-[#121823] px-3 py-2"
          >
            <CheckCircle2
              size={16}
              className={cx("mt-0.5 shrink-0", step.ready ? "text-emerald-400" : "text-amber-400")}
            />
            <div className="min-w-0 flex-1">
              <strong className="block text-sm text-slate-100">{step.label}</strong>
              <span className="text-sm text-slate-300">{step.hint}</span>
            </div>
            <StatusBadge size="sm" tone={step.ready ? "success" : "warning"}>
              {step.ready ? "Pronto" : "Configurar"}
            </StatusBadge>
          </li>
        ))}
      </ul>
      <div className="mt-3 flex flex-wrap gap-3 text-xs">
        <button
          type="button"
          className="inline-flex cursor-pointer items-center gap-1 text-indigo-300 hover:underline"
          onClick={() => onOpenTab("providers")}
        >
          <Sliders size={13} />
          Configurar serviços de voz
        </button>
        <button
          type="button"
          className="inline-flex cursor-pointer items-center gap-1 text-indigo-300 hover:underline"
          onClick={() => onOpenTab("models")}
        >
          <Package size={13} />
          Instalar modelos de voz
        </button>
      </div>
    </Panel>
  );
}

export function VoiceTriggers() {
  const [searchParams, setSearchParams] = useSearchParams();
  const [editor, setEditor] = useState<{ trigger: VoiceTrigger | null } | null>(null);
  const rawTab = searchParams.get("tab");
  const activeTab: VoiceTab = isVoiceTab(rawTab) ? rawTab : "overview";

  const setTab = (next: VoiceTab) => {
    setSearchParams({ tab: next }, { replace: true });
  };

  return (
    <div className="pb-7">
      <VoiceLiveDiagnostic />
      <PageHeader
        title="Comandos de voz"
        description="Configure o que o bot faz quando você fala um comando no canal do TeamSpeak."
      />

      <Tabs
        value={activeTab}
        items={tabItems}
        onChange={setTab}
        label="Seções de comandos de voz"
      />

      {activeTab === "overview" && (
        <div
          id="voice-panel-overview"
          role="tabpanel"
          aria-labelledby="voice-tab-overview"
          className="grid min-w-0 grid-cols-1 gap-5"
        >
          <VoiceSetupChecklist onOpenTab={setTab} />
          <div className="grid min-w-0 grid-cols-1 items-start gap-4 xl:grid-cols-[minmax(0,1.55fr)_minmax(320px,0.75fr)]">
            <div className="min-w-0">
              <VoiceSettings />
            </div>
            <div className="min-w-0">
              <VoiceStatus />
            </div>
          </div>
        </div>
      )}

      {activeTab === "triggers" && (
        <div
          id="voice-panel-triggers"
          role="tabpanel"
          aria-labelledby="voice-tab-triggers"
          className="grid min-w-0 grid-cols-1 items-start gap-4 xl:grid-cols-[minmax(0,1.5fr)_minmax(340px,0.75fr)]"
        >
          <div className="min-w-0">
            <VoiceTriggerList
              onCreate={() => setEditor({ trigger: null })}
              onEdit={(trigger) => setEditor({ trigger })}
            />
            <VoiceHistory />
          </div>
          <div className="min-w-0">
            <VoiceSimulator />
          </div>
        </div>
      )}

      {activeTab === "providers" && (
        <div id="voice-panel-providers" role="tabpanel" aria-labelledby="voice-tab-providers">
          <VoiceEngineProviders />
        </div>
      )}

      {activeTab === "models" && (
        <div id="voice-panel-models" role="tabpanel" aria-labelledby="voice-tab-models">
          <VoiceModelsSection />
        </div>
      )}

      {activeTab === "lab" && (
        <div
          id="voice-panel-lab"
          role="tabpanel"
          aria-labelledby="voice-tab-lab"
          className="grid min-w-0 grid-cols-1 items-start gap-4 xl:grid-cols-[minmax(0,1.4fr)_minmax(320px,0.8fr)]"
        >
          <div className="min-w-0">
            <VoiceEngineTestLab />
          </div>
          <div className="min-w-0">
            <VoiceEngineSessions />
          </div>
        </div>
      )}

      {editor && <VoiceTriggerModal trigger={editor.trigger} onClose={() => setEditor(null)} />}
    </div>
  );
}
