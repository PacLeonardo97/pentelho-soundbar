import { useState } from "react";

import { PageHeader } from "../../components/ui";
import {
  VoiceEngineProviders,
  VoiceEngineSessions,
  VoiceEngineTestLab,
} from "../../components/voiceTriggers/VoiceEnginePanel";
import { VoiceHistory } from "../../components/voiceTriggers/VoiceHistory";
import { VoiceProviders, VoiceStatus } from "../../components/voiceTriggers/VoiceOverview";
import { VoiceSettings } from "../../components/voiceTriggers/VoiceSettings";
import { VoiceSimulator } from "../../components/voiceTriggers/VoiceSimulator";
import { VoiceTriggerList } from "../../components/voiceTriggers/VoiceTriggerList";
import { VoiceTriggerModal } from "../../components/voiceTriggers/VoiceTriggerModal";
import type { VoiceTrigger } from "../../types/voiceTriggers";

export function VoiceTriggers() {
  const [editor, setEditor] = useState<{ trigger: VoiceTrigger | null } | null>(null);

  return (
    <div className="pb-7">
      <PageHeader
        title="Voice Triggers"
        description="Configure comandos de voz reconhecidos pelo bot no TeamSpeak, sem usar o microfone do navegador."
      />
      <VoiceSettings />
      <div className="mt-4 grid items-start gap-4 xl:grid-cols-[minmax(0,1.5fr)_minmax(340px,0.75fr)]">
        <div className="min-w-0">
          <VoiceTriggerList
            onCreate={() => setEditor({ trigger: null })}
            onEdit={(trigger) => setEditor({ trigger })}
          />
          <VoiceHistory />
        </div>
        <div className="min-w-0">
          <VoiceStatus />
          <VoiceSimulator />
          <VoiceEngineTestLab />
          <VoiceEngineSessions />
          <VoiceEngineProviders />
          <VoiceProviders />
        </div>
      </div>
      {editor && <VoiceTriggerModal trigger={editor.trigger} onClose={() => setEditor(null)} />}
    </div>
  );
}
