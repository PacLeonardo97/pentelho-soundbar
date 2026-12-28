export const DEFAULT_ACTION_ERROR =
  "Não foi possível concluir a ação. Verifique a conexão com o bot e tente novamente.";

const SECRET_PATTERNS: Array<[RegExp, string]> = [
  [/\b(Bearer|Basic|Token)\s+[A-Za-z0-9._~+/=-]{6,}/gi, "$1 [redacted]"],
  [/(https?:\/\/)([^:@/\s]+):([^@/\s]+)@/gi, "$1[redacted]:[redacted]@"],
  [
    /((?:api[_-]?key|access[_-]?key|secret[_-]?key|session[_-]?token|password|passwd|senha|token|authorization|xi-api-key)\s*[:=]\s*)(?:"[^"]*"|'[^']*'|[^\s,;]+)/gi,
    "$1[redacted]",
  ],
  [/\b(sk-[A-Za-z0-9]{12,}|AKIA[0-9A-Z]{16})\b/g, "[redacted]"],
];

export function sanitizeTechnicalError(message: string | undefined | null): string {
  if (!message) return "Erro sem detalhes adicionais.";

  let sanitized = message.trim();

  for (const [pattern, replacement] of SECRET_PATTERNS) {
    sanitized = sanitized.replace(pattern, replacement);
  }

  return sanitized || "Erro sem detalhes adicionais.";
}
