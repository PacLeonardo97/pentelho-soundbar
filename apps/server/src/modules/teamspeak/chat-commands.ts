export const nativeCommands = [
  ["help", "lista os comandos"],
  ["sons", "lista os sons cadastrados"],
  ["playvideo <nome ou URL>", "transmite um vídeo local no compartilhamento de tela"],
  ["play <nome ou URL>", "reproduz um som ou música"],
  ["search <nome>", "pesquisa músicas"],
  ["select <número>", "seleciona um resultado"],
  ["playlist <URL>", "adiciona uma playlist à fila"],
  ["stop", "interrompe a reprodução"],
  ["pause", "pausa a reprodução"],
  ["resume", "retoma a reprodução"],
  ["shuffle", "embaralha a fila"],
  ["previous", "reproduz o áudio anterior"],
  ["repeat", "alterna a repetição"],
  ["seek <segundos>", "avança para uma posição"],
  ["skip", "pula o áudio atual"],
  ["volume <0-100>", "ajusta o volume"],
  ["join", "entra no seu canal"],
  ["leave", "volta ao canal padrão"],
  ["queue", "mostra a fila"],
  ["clearqueue", "limpa a fila"],
  ["nowplaying", "mostra o áudio atual"],
  ["status", "mostra o estado do bot"],
] as const;

export const reservedCommands = new Set(nativeCommands.map(([usage]) => usage.split(" ")[0]));

export function commandFromName(name: string): string {
  return name
    .normalize("NFKD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .trim()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 32);
}

export function parseChatCommand(
  message: string,
  prefix: string,
): { command: string; args: string[] } | null {
  const text = message.trim();
  const call = prefix.trim();
  if (!call || (text !== call && !text.startsWith(`${call} `))) return null;

  const parts = text.slice(call.length).trim().split(/\s+/).filter(Boolean);

  return { command: (parts.shift() || "help").toLowerCase(), args: parts };
}

export function helpMessage(
  prefix: string,
  custom: Array<{ trigger: string; name: string }>,
): string {
  return [
    `Comandos do bot:`,
    ...nativeCommands.map(([usage, description]) => `${prefix} ${usage} — ${description}`),
    ...(custom.length
      ? ["Personalizados:", ...custom.map((item) => `${prefix} ${item.trigger} — ${item.name}`)]
      : []),
  ].join("\n");
}
