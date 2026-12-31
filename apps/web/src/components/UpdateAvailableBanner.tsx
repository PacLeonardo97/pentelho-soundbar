import { RefreshCw, X } from "lucide-react";

import { DEBUG } from "../lib/api";
import { useAppVersionCheck } from "../lib/version-check";
import { Button } from "./ui";

export function UpdateAvailableBanner({
  manifestUrl = "/version.json",
  enabled = true,
}: { manifestUrl?: string; enabled?: boolean } = {}) {
  const { updateAvailable, chunkError, dismissed, dismiss, reload } = useAppVersionCheck(
    !DEBUG && enabled,
    manifestUrl,
  );

  if (!updateAvailable || dismissed) return null;

  return (
    <div
      role="status"
      aria-live="polite"
      data-testid="update-available-banner"
      className="mb-4 flex flex-wrap items-center justify-between gap-3 rounded-xl border border-indigo-500/40 bg-indigo-950/60 px-4 py-3 text-sm text-indigo-100"
    >
      <div className="min-w-0 flex-1">
        <p className="font-medium text-indigo-50">Nova versão do painel disponível</p>
        <p className="text-xs text-indigo-200/80">
          {chunkError
            ? "Alguns recursos foram atualizados no servidor. Atualize a página quando puder para carregar a versão mais recente."
            : "Atualize a página quando desejar aplicar as melhorias. Nenhuma transmissão em andamento será interrompida automaticamente."}
        </p>
      </div>
      <div className="flex shrink-0 items-center gap-2">
        <Button type="button" className="h-8 px-3 text-xs" onClick={reload}>
          <RefreshCw size={14} aria-hidden="true" />
          Atualizar agora
        </Button>
        <Button
          type="button"
          variant="subtle"
          className="h-8 px-3 text-xs"
          aria-label="Adiar atualização"
          onClick={dismiss}
        >
          <X size={14} aria-hidden="true" />
          Depois
        </Button>
      </div>
    </div>
  );
}
