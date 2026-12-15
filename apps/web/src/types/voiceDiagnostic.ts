/** Sanitized VoiceError returned by REST and voice diagnostic events. */
export type VoiceDiagnostic = {
  provider: string;
  category: string;
  model: string | null;
  voice: string | null;
  code: string;
  httpStatus: number | null;
  providerCode: string | null;
  message: string;
  technicalDetails: string;
  responseBody?: string | null;
  possibleCause: string;
  recommendedAction: string;
  recoverable: boolean;
  correlationId: string;
};

export function readVoiceDiagnostic(value: unknown): VoiceDiagnostic | undefined {
  if (!value || typeof value !== "object") return;

  const record = value as Record<string, unknown>;
  const strings = [
    "provider",
    "category",
    "code",
    "message",
    "technicalDetails",
    "possibleCause",
    "recommendedAction",
    "correlationId",
  ];
  if (!strings.every((key) => typeof record[key] === "string")) return;
  if (
    !["model", "voice", "providerCode"].every(
      (key) => record[key] === null || typeof record[key] === "string",
    )
  )
    return;
  if (record.httpStatus !== null && typeof record.httpStatus !== "number") return;
  if (typeof record.recoverable !== "boolean") return;
  if (
    record.responseBody !== undefined &&
    record.responseBody !== null &&
    typeof record.responseBody !== "string"
  )
    return;

  return record as VoiceDiagnostic;
}
