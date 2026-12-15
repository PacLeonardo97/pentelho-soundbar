import { useState } from "react";

import { BackendError } from "../../lib/api";
import type { VoiceDiagnostic } from "../../types/voiceDiagnostic";
import { Alert, Button } from "../ui";

type Props = { error?: Error; diagnostic?: VoiceDiagnostic; fallbackProvider?: string | null };

export function VoiceDiagnosticAlert({ error, diagnostic, fallbackProvider }: Props) {
  const [copyStatus, setCopyStatus] = useState("");
  const detail = diagnostic ?? (error instanceof BackendError ? error.diagnostic : undefined);
  if (!detail)
    return <Alert>{error?.message || "Não foi possível concluir a operação de voz."}</Alert>;

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(JSON.stringify({ ...detail, fallbackProvider }, null, 2));
      setCopyStatus("Diagnóstico copiado.");
    } catch {
      setCopyStatus(
        "Não foi possível copiar. Selecione os detalhes abaixo para copiar manualmente.",
      );
    }
  };

  return (
    <Alert>
      <div className="grid gap-2">
        <p>{detail.message}</p>
        {fallbackProvider && (
          <p>
            Falha em {detail.provider}. A síntese foi concluída usando {fallbackProvider} como
            fallback.
          </p>
        )}
        <p>Possível causa: {detail.possibleCause}</p>
        <p>Ação recomendada: {detail.recommendedAction}</p>
        <details>
          <summary className="cursor-pointer">Detalhes técnicos</summary>
          <dl className="mt-2 grid gap-1 text-xs">
            <div>
              Provider: {detail.provider} · Categoria: {detail.category}
            </div>
            <div>
              Modelo: {detail.model || "Não informado"} · Voz: {detail.voice || "Não informada"}
            </div>
            <div>
              Código interno: {detail.code} · Código do provider:{" "}
              {detail.providerCode || "Não informado"}
            </div>
            <div>HTTP confirmado: {detail.httpStatus ?? "Sem resposta HTTP"}</div>
            <div>
              Pode tentar novamente:{" "}
              {detail.recoverable ? "Sim" : "Corrija a configuração antes de tentar"}
            </div>
            <div>Correlação: {detail.correlationId}</div>
          </dl>
          <pre className="mt-2 max-h-60 overflow-auto text-xs whitespace-pre-wrap break-words">
            {detail.technicalDetails}
          </pre>
          {detail.responseBody && (
            <pre className="mt-2 max-h-60 overflow-auto text-xs whitespace-pre-wrap break-words">
              {detail.responseBody}
            </pre>
          )}
        </details>
        <Button type="button" onClick={() => void copy()}>
          Copiar diagnóstico
        </Button>
        <span role="status">{copyStatus}</span>
      </div>
    </Alert>
  );
}
