import { useQuery } from "@tanstack/react-query";
import { CheckCircle2, Cpu, FlaskConical, ListChecks, Settings2, Sliders } from "lucide-react";
import { useState } from "react";
import { Link, useSearchParams } from "react-router-dom";

import { PageHeader, Panel, SectionHeading } from "../../components/ui";
import {
  VoiceEngineProviders,
  VoiceEngineSessions,
  VoiceEngineTestLab,
} from "../../components/voiceTriggers/VoiceEnginePanel";
import { VoiceHistory } from "../../components/voiceTriggers/VoiceHistory";
import { VoiceStatus } from "../../components/voiceTriggers/VoiceOverview";
import { VoiceSettings } from "../../components/voiceTriggers/VoiceSettings";
import { VoiceSimulator } from "../../components/voiceTriggers/VoiceSimulator";
import { VoiceTriggerList } from "../../components/voiceTriggers/VoiceTriggerList";
import { VoiceTriggerModal } from "../../components/voiceTriggers/VoiceTriggerModal";
import { cx } from "../../lib/class-names";
import { resourceOptions } from "../../lib/query-options";
import type { VoiceEngineProviderHealth, VoiceTrigger } from "../../types/voiceTriggers";

type VoiceTab = "overview" | "triggers" | "providers" | "lab";

const tabs: { id: VoiceTab; label: string; icon: typeof Settings2 }[] = [
  { id: "overview", label: "Visão Geral & Config", icon: Settings2 },
  { id: "triggers", label: "Triggers & Histórico", icon: ListChecks },
  { id: "providers", label: "Providers & Integrações", icon: Cpu },
  { id: "lab", label: "Laboratório & Sessões", icon: FlaskConical },
];

function isVoiceTab(value: string | null): value is VoiceTab {
  return value === "overview" || value === "triggers" || value === "providers" || value === "lab";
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
          className="inline-flex items-center gap-1 text-indigo-300 hover:underline"
          onClick={() => onOpenTab("providers")}
        >
          <Sliders size={13} />
          Configurar providers →
        </button>
        <Link to="/voice-models" className="text-indigo-300 hover:underline">
          Instalar modelos →
        </Link>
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
      <PageHeader
        title="Voice Engine & Triggers"
        description="Gerencie configurações, triggers, providers modulares e testes de voz de forma separada."
      />

      <nav
        aria-label="Seções do Voice Engine"
        className="mb-4 flex flex-wrap gap-2 border-b border-[#2c3749] pb-3"
      >
        {tabs.map((tab) => {
          const Icon = tab.icon;
          const active = activeTab === tab.id;

          return (
            <button
              key={tab.id}
              type="button"
              onClick={() => setTab(tab.id)}
              className={cx(
                "inline-flex items-center gap-2 rounded-lg border px-3.5 py-2 text-sm font-medium transition-colors",
                active
                  ? "border-indigo-500 bg-indigo-500/15 text-indigo-200"
                  : "border-[#2c3749] bg-[#161d29] text-slate-300 hover:border-[#3c4b64] hover:text-slate-100",
              )}
            >
              <Icon size={15} />
              {tab.label}
            </button>
          );
        })}
      </nav>

      {activeTab === "overview" && (
        <div className="grid items-start gap-4 xl:grid-cols-[minmax(0,1.55fr)_minmax(320px,0.75fr)]">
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
        <div className="grid items-start gap-4 xl:grid-cols-[minmax(0,1.5fr)_minmax(340px,0.75fr)]">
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

      {activeTab === "providers" && <VoiceEngineProviders />}

      {activeTab === "lab" && (
        <div className="grid items-start gap-4 xl:grid-cols-[minmax(0,1.4fr)_minmax(320px,0.8fr)]">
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
