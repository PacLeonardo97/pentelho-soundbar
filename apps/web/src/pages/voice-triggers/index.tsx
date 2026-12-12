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

import { PageHeader, Panel, SectionHeading, type TabItem, Tabs } from "../../components/ui";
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
        Visão Geral & Config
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
        Triggers & Histórico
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
        Providers & Integrações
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
        Laboratório & Sessões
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
      label: "1. VAD (Earshot)",
      ready: isCategoryReady("vad"),
      hint: "Segmentação neural de fala em Rust",
    },
    {
      label: "2. Wake Word (KWS)",
      ready: isCategoryReady("kws"),
      hint: "Detecta a palavra de ativação",
    },
    {
      label: "3. STT (Whisper / Vosk)",
      ready: isCategoryReady("stt"),
      hint: "Transcreve o comando falado",
    },
    {
      label: "4. TTS (Piper / eSpeak)",
      ready: isCategoryReady("tts"),
      hint: "Fala confirmações no canal",
    },
  ];

  return (
    <Panel aria-labelledby="voice-checklist-title">
      <SectionHeading
        id="voice-checklist-title"
        title="O que precisa estar pronto"
        description="Resumo rápido do pipeline modular de voz."
      />
      <ul className="grid gap-2.5">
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
              <strong className="block text-xs text-slate-100">{step.label}</strong>
              <span className="text-[11px] text-slate-400">{step.hint}</span>
            </div>
            <span
              className={cx(
                "rounded-full border px-2 py-0.5 text-[11px]",
                step.ready
                  ? "border-emerald-700 text-emerald-300"
                  : "border-amber-700 text-amber-300",
              )}
            >
              {step.ready ? "Pronto" : "Configurar"}
            </span>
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
          Configurar providers →
        </button>
        <button
          type="button"
          className="inline-flex cursor-pointer items-center gap-1 text-indigo-300 hover:underline"
          onClick={() => onOpenTab("models")}
        >
          <Package size={13} />
          Instalar modelos →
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
        title="Voice Engine & Triggers"
        description="Gerencie configurações, triggers, providers modulares, modelos e testes de voz em abas separadas."
      />

      <Tabs value={activeTab} items={tabItems} onChange={setTab} label="Seções do Voice Engine" />

      {activeTab === "overview" && (
        <div
          id="voice-panel-overview"
          role="tabpanel"
          aria-labelledby="voice-tab-overview"
          className="grid items-start gap-4 xl:grid-cols-[minmax(0,1.55fr)_minmax(320px,0.75fr)]"
        >
          <div className="min-w-0">
            <VoiceSettings />
          </div>
          <div className="grid min-w-0 gap-4">
            <VoiceStatus />
            <VoiceSetupChecklist onOpenTab={setTab} />
          </div>
        </div>
      )}

      {activeTab === "triggers" && (
        <div
          id="voice-panel-triggers"
          role="tabpanel"
          aria-labelledby="voice-tab-triggers"
          className="grid items-start gap-4 xl:grid-cols-[minmax(0,1.5fr)_minmax(340px,0.75fr)]"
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
          className="grid items-start gap-4 xl:grid-cols-[minmax(0,1.4fr)_minmax(320px,0.8fr)]"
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
