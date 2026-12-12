import { useVoiceDiagnostics } from "../../state/voice-diagnostics";
import { Button } from "../ui";
import { VoiceDiagnosticAlert } from "./VoiceDiagnosticAlert";

export function VoiceLiveDiagnostic() {
  const latest = useVoiceDiagnostics((state) => state.latest);
  const clear = useVoiceDiagnostics((state) => state.clear);
  if (!latest) return null;

  return (
    <div className="grid gap-2">
      <VoiceDiagnosticAlert {...latest} />
      <Button type="button" variant="subtle" onClick={clear}>
        Dispensar diagnóstico
      </Button>
    </div>
  );
}
