import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { VoiceDiagnosticAlert } from "../../src/components/voiceTriggers/VoiceDiagnosticAlert";
import type { VoiceDiagnostic } from "../../src/types/voiceDiagnostic";

const diagnostic: VoiceDiagnostic = {
  provider: "elevenlabs",
  category: "tts",
  model: "model",
  voice: "voice",
  code: "remote_not_found",
  httpStatus: 404,
  providerCode: "voice_not_found",
  message: "O recurso solicitado não foi encontrado no provider.",
  technicalDetails: '{"message":"Voice unavailable"}',
  possibleCause: "O identificador da voz pode estar incorreto.",
  recommendedAction: "Confira a voz configurada.",
  recoverable: false,
  correlationId: "correlation-test",
};

describe("VoiceDiagnosticAlert", () => {
  it("renders Portuguese guidance, technical disclosure and fallback identity", () => {
    const { container } = render(
      <VoiceDiagnosticAlert diagnostic={diagnostic} fallbackProvider="piper" />,
    );

    expect(screen.getByText(/Possível causa:/)).toBeInTheDocument();
    expect(screen.getByText(/Ação recomendada:/)).toBeInTheDocument();
    expect(container.querySelector("details")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Copiar diagnóstico/ })).toBeInTheDocument();
    expect(container.textContent).toContain("correlation-test");
    expect(container.textContent).toContain("elevenlabs");
    expect(container.textContent).toContain("piper");
    expect(container.textContent).toContain("HTTP confirmado: 404");
  });
});
