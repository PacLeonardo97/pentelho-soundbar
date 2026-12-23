import { describe, expect, it } from "vitest";

import { DEFAULT_ACTION_ERROR, sanitizeTechnicalError } from "../../src/lib/error-display";

describe("error-display sanitization", () => {
  it("redacts Bearer tokens, URL credentials, API keys and passwords", () => {
    const raw =
      "Falha ao chamar https://admin:supersecret@api.example.com/v1 com Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig e api_key=sk-1234567890abcdef123456 password=minhasenha";
    const sanitized = sanitizeTechnicalError(raw);

    expect(sanitized).not.toContain("supersecret");
    expect(sanitized).not.toContain("eyJhbGciOiJIUzI1NiJ9");
    expect(sanitized).not.toContain("sk-1234567890abcdef123456");
    expect(sanitized).not.toContain("minhasenha");
    expect(sanitized).toContain("[redacted]");
  });

  it("handles empty or null errors with a clean fallback", () => {
    expect(sanitizeTechnicalError("")).toBe("Erro sem detalhes adicionais.");
    expect(sanitizeTechnicalError(null)).toBe("Erro sem detalhes adicionais.");
    expect(DEFAULT_ACTION_ERROR).toMatch(/Não foi possível concluir a ação/);
  });
});
