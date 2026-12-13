import type {
  VoiceHistoryEntry,
  VoiceHistoryPage,
  VoiceModelInfo,
  VoiceProvider,
  VoiceRecognitionStatus,
  VoiceSettings,
  VoiceSimulationResult,
  VoiceTrigger,
  VoiceTriggerInput,
} from "../types/voiceTriggers";

const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value)) as T;
const now = () => new Date().toISOString();

const initialTriggers: VoiceTrigger[] = [
  {
    id: "voice-1",
    name: "Tocar música",
    description: "Pesquisa uma faixa pelo nome informado depois do comando.",
    phrases: ["toca a música {query}", "pesquisa {query}"],
    matchType: "pattern",
    action: "music.play",
    parameters: { query: "{query}" },
    priority: 100,
    cooldownSeconds: 3,
    minConfidence: 0.75,
    requireWakeWord: true,
    permissions: ["admin", "moderador"],
    responseTts: "Tocando {query}",
    enabled: true,
    createdAt: "2026-12-01T12:00:00.000Z",
    updatedAt: "2026-12-01T12:00:00.000Z",
  },
  {
    id: "voice-2",
    name: "Pausar música",
    description: "Interrompe temporariamente a faixa atual.",
    phrases: ["pausa a música", "pausar"],
    matchType: "contains",
    action: "music.pause",
    parameters: {},
    priority: 120,
    cooldownSeconds: 1,
    minConfidence: 0.8,
    requireWakeWord: true,
    permissions: ["admin", "moderador"],
    responseTts: "Música pausada",
    enabled: true,
    createdAt: "2026-12-01T12:05:00.000Z",
    updatedAt: "2026-12-01T12:05:00.000Z",
  },
  {
    id: "voice-3",
    name: "Buzina",
    description: "Reproduz o efeito Buzina do Soundboard.",
    phrases: ["toca a buzina"],
    matchType: "exact",
    action: "sound.play",
    parameters: { soundId: 1 },
    priority: 80,
    cooldownSeconds: 5,
    minConfidence: 0.7,
    requireWakeWord: false,
    permissions: ["todos"],
    responseTts: "",
    enabled: false,
    createdAt: "2026-12-01T12:10:00.000Z",
    updatedAt: "2026-12-01T12:10:00.000Z",
  },
];

export function createVoiceTriggerMock() {
  let sequence = 10;
  let triggers = clone(initialTriggers);
  let settings: VoiceSettings = {
    enabled: false,
    language: "pt-BR",
    recognitionMode: "restricted",
    wakeWord: "Pentelho",
    wakeWordSensitivity: 0.7,
    wakeWordTimeoutSeconds: 6,
    wakeWordProvider: "vosk",
    wakeWordModel: "vosk-model-small-pt-0.3",
    sttProvider: "vosk",
    sttModel: "vosk-model-small-pt-0.3",
    whisperThreads: 2,
    ttsEnabled: false,
    ttsProvider: "piper",
    ttsModel: "pt_BR-faber-medium",
    ttsVoice: "pt_BR-faber-medium",
    ttsSpeed: 1,
    ttsVolume: 80,
    unrecognizedResponseTts: "não entendi",
  };
  const kwsAudio = new Map<string, string>();
  const models: VoiceModelInfo[] = [
    {
      id: "vosk-model-small-pt-0.3",
      name: "Vosk Português Pequeno (0.3)",
      provider: "vosk",
      kind: "stt",
      language: "pt-BR",
      description: "Modelo compacto em português.",
      sizeLabel: "31 MB",
      installed: true,
      removable: true,
      active: true,
      loaded: false,
    },
    {
      id: "ggml-tiny.bin",
      name: "Whisper Tiny Multilingual",
      provider: "whisper",
      kind: "stt",
      language: "multilingual",
      description: "Modelo Whisper Tiny multilíngue em FP16.",
      sizeLabel: "75 MB",
      installed: false,
      removable: false,
    },
    {
      id: "ggml-tiny-q5_1.bin",
      name: "Whisper Tiny Multilingual (Q5_1)",
      provider: "whisper",
      kind: "stt",
      language: "multilingual",
      description: "Whisper Tiny quantizado Q5_1 — menor uso de RAM e maior velocidade.",
      sizeLabel: "31 MB",
      installed: false,
      removable: false,
    },
    {
      id: "ggml-base.bin",
      name: "Whisper Base Multilingual",
      provider: "whisper",
      kind: "stt",
      language: "multilingual",
      description: "Modelo Whisper Base multilíngue em FP16.",
      sizeLabel: "142 MB",
      installed: false,
      removable: false,
    },
    {
      id: "ggml-base-q5_1.bin",
      name: "Whisper Base Multilingual (Q5_1 · Recomendado)",
      provider: "whisper",
      kind: "stt",
      language: "multilingual",
      description:
        "Modelo inicial recomendado para Raspberry Pi 5 (equilíbrio velocidade/precisão).",
      sizeLabel: "57 MB",
      installed: true,
      removable: true,
    },
    {
      id: "ggml-small.bin",
      name: "Whisper Small Multilingual",
      provider: "whisper",
      kind: "stt",
      language: "multilingual",
      description: "Modelo Whisper Small multilíngue em FP16.",
      sizeLabel: "466 MB",
      installed: false,
      removable: false,
    },
    {
      id: "ggml-small-q5_1.bin",
      name: "Whisper Small Multilingual (Q5_1)",
      provider: "whisper",
      kind: "stt",
      language: "multilingual",
      description: "Whisper Small quantizado Q5_1 — alta precisão multilíngue.",
      sizeLabel: "181 MB",
      installed: false,
      removable: false,
    },
    {
      id: "pt_BR-faber-medium",
      name: "Piper PT-BR — Faber (Medium)",
      provider: "piper",
      kind: "tts",
      language: "pt-BR",
      description: "Voz masculina natural em português do Brasil.",
      sizeLabel: "63 MB",
      installed: true,
      removable: true,
      active: true,
      loaded: false,
    },
    {
      id: "pt_BR-cadu-medium",
      name: "Piper PT-BR — Cadu (Medium)",
      provider: "piper",
      kind: "tts",
      language: "pt-BR",
      description: "Voz masculina Cadu em português do Brasil.",
      sizeLabel: "63 MB",
      installed: false,
      removable: false,
    },
  ];
  const providers: VoiceProvider[] = [
    {
      id: "vosk",
      name: "Vosk Offline (vosk-model-small-pt-0.3)",
      kind: "stt",
      available: true,
      latencyMs: 92,
      error: null,
    },
    {
      id: "whisper",
      name: "Whisper Offline (ggml-base-q5_1.bin)",
      kind: "stt",
      available: true,
      latencyMs: 380,
      error: null,
    },
    {
      id: "piper",
      name: "Piper TTS (Local Offline)",
      kind: "tts",
      available: true,
      latencyMs: 72,
      error: null,
    },
    {
      id: "espeak-ng",
      name: "eSpeak NG (Local Offline)",
      kind: "tts",
      available: false,
      latencyMs: null,
      error: "Binário espeak-ng não instalado no ambiente de demonstração",
    },
  ];
  let history: VoiceHistoryEntry[] = [
    {
      id: "execution-3",
      triggerId: "voice-1",
      triggerName: "Tocar música",
      phraseMatched: "toca a música {query}",
      action: "music.play",
      status: "completed",
      confidence: 0.94,
      latencyMs: 231,
      executedAt: "2026-12-08T14:52:00.000Z",
      error: null,
    },
    {
      id: "execution-2",
      triggerId: "voice-2",
      triggerName: "Pausar música",
      phraseMatched: "pausa a música",
      action: "music.pause",
      status: "completed",
      confidence: 0.97,
      latencyMs: 166,
      executedAt: "2026-12-08T14:40:00.000Z",
      error: null,
    },
    {
      id: "execution-1",
      triggerId: "voice-1",
      triggerName: "Tocar música",
      phraseMatched: "toca a música {query}",
      action: "music.play",
      status: "error",
      confidence: 0.88,
      latencyMs: 840,
      executedAt: "2026-12-08T14:21:00.000Z",
      error: "Provider de música indisponível",
    },
  ];

  function status(): VoiceRecognitionStatus {
    return settings.enabled
      ? {
          state: "listening",
          detail: "Reconhecimento ativo no canal Laaal. Nenhum áudio passa pelo navegador.",
          lastRecognizedAt: history[0]?.executedAt ?? null,
          simulation: true,
        }
      : {
          state: "disabled",
          detail: "O reconhecimento global está desativado.",
          lastRecognizedAt: history[0]?.executedAt ?? null,
          simulation: true,
        };
  }

  function addHistory(
    trigger: VoiceTrigger | null,
    phrase: string,
    result: VoiceHistoryEntry["status"],
    confidence: number,
    error: string | null = null,
  ) {
    history.unshift({
      id: `execution-${++sequence}`,
      triggerId: trigger?.id ?? null,
      triggerName: trigger?.name ?? "Sem correspondência",
      phraseMatched: phrase,
      action: trigger?.action ?? null,
      status: result,
      confidence,
      latencyMs: 120 + (sequence % 5) * 23,
      executedAt: now(),
      error,
    });
    history = history.slice(0, 100);
  }

  function simulate(text: string): VoiceSimulationResult {
    const started = Date.now();
    const normalized = text.trim().toLocaleLowerCase("pt-BR");
    const confidence = 0.95;
    if (!settings.enabled) {
      addHistory(null, "Reconhecimento desativado", "ignored", 0);

      return {
        recognized: false,
        matchedTrigger: null,
        phraseMatched: null,
        parameters: {},
        confidence: 0,
        responseTts: null,
        message: "Ative o reconhecimento global para testar um comando.",
        simulation: true,
      };
    }

    const wakePattern = new RegExp(`^${escapeRegExp(settings.wakeWord)}[,:]?\\s*`, "i");
    const hasWakeWord = wakePattern.test(text.trim());
    const commandText = text.trim().replace(wakePattern, "").toLocaleLowerCase("pt-BR");
    const candidates = triggers
      .filter((trigger) => trigger.enabled && confidence >= trigger.minConfidence)
      .sort((a, b) => b.priority - a.priority);

    for (const trigger of candidates) {
      if (trigger.requireWakeWord && !hasWakeWord) continue;

      for (const phrase of trigger.phrases) {
        const match = matchPhrase(commandText, normalized, phrase, trigger.matchType);
        if (!match) continue;

        const parameters = interpolateParameters(trigger.parameters, match);
        const responseTts = trigger.responseTts
          ? interpolate(trigger.responseTts, parameters)
          : null;
        addHistory(trigger, phrase, "simulated", confidence);

        return {
          recognized: true,
          matchedTrigger: { id: trigger.id, name: trigger.name, action: trigger.action },
          phraseMatched: phrase,
          parameters,
          confidence,
          responseTts,
          message: `Comando reconhecido em ${Date.now() - started + 120} ms. Nenhuma ação foi executada.`,
          simulation: true,
        };
      }
    }

    addHistory(null, "Nenhuma frase correspondente", "ignored", confidence);

    return {
      recognized: false,
      matchedTrigger: null,
      phraseMatched: null,
      parameters: {},
      confidence,
      responseTts: null,
      message: hasWakeWord
        ? "Nenhum trigger habilitado correspondeu à frase."
        : `Comece com “${settings.wakeWord}” ou use um trigger que não exija a palavra de ativação.`,
      simulation: true,
    };
  }

  function updateSettings(body?: unknown): unknown {
    settings = {
      ...settings,
      ...(body as Partial<VoiceSettings>),
    };

    return clone(settings);
  }

  function installModel(body?: unknown): unknown {
    const modelId = String((body as { modelId?: unknown })?.modelId ?? "");

    const found = models.find((model) => model.id === modelId);

    if (!found) {
      throw new Error("Modelo não encontrado");
    }

    found.installed = true;
    found.removable = found.provider !== "espeak-ng";

    return {
      id: found.id,
      name: found.name,
      provider: found.provider,
      kind: found.kind,
      status: "completed",
      percent: 100,
      downloadedBytes: 0,
      totalBytes: null,
      stage: "Instalação concluída",
      error: null,
    };
  }

  function installExternalModel(body?: unknown): unknown {
    const input = body as {
      provider?: string;
      url?: string;
      modelId?: string;
    };

    const provider = input.provider === "vosk" ? "vosk" : "piper";
    const kind = provider === "vosk" ? "stt" : "tts";

    const id =
      input.modelId?.trim() ||
      input.url
        ?.split("/")
        .pop()
        ?.replace(/\.(onnx|zip)$/i, "") ||
      `external-${++sequence}`;

    const name = `${provider === "vosk" ? "Vosk" : "Piper"} (${id})`;

    const existing = models.find((model) => model.provider === provider && model.id === id);

    if (existing) {
      existing.installed = true;
      existing.removable = true;
    } else {
      models.unshift({
        id,
        name,
        provider,
        kind,
        language: "externo",
        description: "Modelo externo instalado no modo de demonstração.",
        sizeLabel: "Local",
        installed: true,
        removable: true,
      });
    }

    return {
      id,
      name,
      provider,
      kind,
      status: "completed",
      percent: 100,
      downloadedBytes: 0,
      totalBytes: null,
      stage: "Instalação concluída",
      error: null,
    };
  }

  function importKwsModel(body: unknown): VoiceModelInfo {
    const input = body as { filename?: string; wakeWord?: string; dataBase64?: string };
    const word = input.wakeWord
      ?.normalize("NFD")
      .replace(/\p{M}/gu, "")
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, " ")
      .trim();
    if (!word || !input.dataBase64 || !input.filename?.toLowerCase().endsWith(".wav"))
      throw new Error("Informe a palavra de ativação e uma amostra WAV");

    const id = `${word.replaceAll(" ", "_")}__${crypto.randomUUID()}.wav`;
    const sample: VoiceModelInfo = {
      id,
      name: `KWS (${word})`,
      provider: "native_kws",
      kind: "kws",
      language: "pt-BR",
      description: "Amostra simulada de desenvolvimento; não foi instalada no servidor",
      sizeLabel: "Simulado",
      installed: true,
      removable: true,
    };
    models.unshift(sample);
    kwsAudio.set(id, input.dataBase64);

    return clone(sample);
  }

  function deleteModel(provider: string, id: string): unknown {
    const found = models.find((model) => model.provider === provider && model.id === id);

    if (!found) {
      throw new Error("Modelo não encontrado");
    }

    if (found.active || found.loaded) {
      throw new Error("Não é possível remover um modelo que está ativo ou carregado em memória.");
    }

    kwsAudio.delete(id);
    found.installed = false;
    found.removable = false;

    return { ok: true };
  }

  function listTemplates() {
    return [
      {
        action: "music.play",
        defaultTemplate: "Tocando no {provider} a música {query}.",
        variables: ["provider", "query", "trackTitle", "artistName", "username"],
        exampleRendered: "Tocando no YouTube Music a música Queen Bohemian Rhapsody.",
      },
      {
        action: "music.pause",
        defaultTemplate: "Pausando a música.",
        variables: ["username"],
        exampleRendered: "Pausando a música.",
      },
      {
        action: "music.resume",
        defaultTemplate: "Retomando a reprodução.",
        variables: ["username"],
        exampleRendered: "Retomando a reprodução.",
      },
      {
        action: "music.skip",
        defaultTemplate: "Pulando para a próxima música.",
        variables: ["username"],
        exampleRendered: "Pulando para a próxima música.",
      },
      {
        action: "playback.stop",
        defaultTemplate: "Parando a reprodução.",
        variables: ["username"],
        exampleRendered: "Parando a reprodução.",
      },
      {
        action: "playback.volume",
        defaultTemplate: "Ajustando o volume para {volume} por cento.",
        variables: ["volume", "username"],
        exampleRendered: "Ajustando o volume para 35 por cento.",
      },
      {
        action: "video.play",
        defaultTemplate: "Reproduzindo o vídeo {query}.",
        variables: ["query", "videoName", "videoId", "username"],
        exampleRendered: "Reproduzindo o vídeo Trailer Oficial.",
      },
      {
        action: "video.stop",
        defaultTemplate: "Parando a reprodução do vídeo.",
        variables: ["username"],
        exampleRendered: "Parando a reprodução do vídeo.",
      },
      {
        action: "tts.speak",
        defaultTemplate: "Claro, vou falar.",
        variables: ["text", "username"],
        exampleRendered: "Claro, vou falar.",
      },
      {
        action: "sound.play",
        defaultTemplate: "Reproduzindo o som {soundName}.",
        variables: ["soundName", "soundId", "username"],
        exampleRendered: "Reproduzindo o som Buzina.",
      },
      {
        action: "bot.move",
        defaultTemplate: "Movendo para o canal {channelName}.",
        variables: ["channelName", "channelId", "username"],
        exampleRendered: "Movendo para o canal Sala Geral.",
      },
    ];
  }

  function previewTts(body?: unknown) {
    const input = body as { template?: string; speak?: boolean };
    const rendered = (input.template ?? "").trim();

    return {
      rendered,
      spoken: Boolean(input.speak && settings.ttsEnabled && rendered),
      ttsError: null,
    };
  }

  function createTrigger(body?: unknown): unknown {
    const input = body as VoiceTriggerInput;
    const timestamp = now();

    const trigger: VoiceTrigger = {
      ...clone(input),
      id: `voice-${++sequence}`,
      createdAt: timestamp,
      updatedAt: timestamp,
    };

    triggers.push(trigger);

    return clone(trigger);
  }

  function simulateTrigger(body?: unknown): unknown {
    const input = body as { text?: unknown };

    const text = typeof input?.text === "string" ? input.text : "";

    if (!text.trim()) {
      throw new Error("Digite uma frase para simular");
    }

    return simulate(text);
  }

  function duplicateTrigger(id: string): unknown {
    const original = triggers.find((trigger) => trigger.id === id);

    if (!original) {
      throw new Error("Trigger não encontrado");
    }

    const timestamp = now();

    const duplicate: VoiceTrigger = {
      ...clone(original),
      id: `voice-${++sequence}`,
      name: `${original.name} (cópia)`,
      enabled: false,
      createdAt: timestamp,
      updatedAt: timestamp,
    };

    triggers.push(duplicate);

    return clone(duplicate);
  }

  function handleTriggerById(id: string, method: string, body?: unknown): unknown {
    const index = triggers.findIndex((trigger) => trigger.id === id);

    if (index < 0) {
      throw new Error("Trigger não encontrado");
    }

    if (method === "PATCH") {
      const current = triggers[index]!;

      triggers[index] = {
        ...current,
        ...(body as Partial<VoiceTriggerInput>),
        id: current.id,
        createdAt: current.createdAt,
        updatedAt: now(),
      };

      return clone(triggers[index]);
    }

    if (method === "DELETE") {
      triggers = triggers.filter((trigger) => trigger.id !== id);

      return { ok: true };
    }

    return undefined;
  }

  function handleDynamicRoute(pathname: string, method: string, body?: unknown): unknown {
    const modelDeleteMatch = pathname.match(/^\/voice-triggers\/models\/([^/]+)\/([^/]+)$/);

    if (modelDeleteMatch && method === "GET" && modelDeleteMatch[1] === "native_kws") {
      const audioBase64 = kwsAudio.get(decodeURIComponent(modelDeleteMatch[2] ?? ""));
      if (!audioBase64) throw new Error("Amostra KWS não encontrada");

      return { audioBase64 };
    }

    if (modelDeleteMatch && method === "DELETE") {
      return deleteModel(
        decodeURIComponent(modelDeleteMatch[1] ?? ""),
        decodeURIComponent(modelDeleteMatch[2] ?? ""),
      );
    }

    const duplicateMatch = pathname.match(/^\/voice-triggers\/([^/]+)\/duplicate$/);

    if (duplicateMatch && method === "POST") {
      return duplicateTrigger(decodeURIComponent(duplicateMatch[1] ?? ""));
    }

    const idMatch = pathname.match(/^\/voice-triggers\/([^/]+)$/);

    if (idMatch) {
      return handleTriggerById(decodeURIComponent(idMatch[1] ?? ""), method, body);
    }

    return undefined;
  }

  function handle(path: string, method: string, body?: unknown): unknown {
    const [pathname = "", query = ""] = path.split("?");

    const routes: Record<string, () => unknown> = {
      "GET /voice-triggers/settings": () => clone(settings),
      "PATCH /voice-triggers/settings": () => updateSettings(body),
      "GET /voice-triggers/status": () => status(),
      "GET /voice-triggers/providers": () => clone(providers),
      "GET /voice-triggers/models": () => clone(models),
      "GET /voice-triggers/templates": () => listTemplates(),
      "POST /voice-triggers/tts/preview": () => previewTts(body),
      "POST /voice-triggers/models/import-kws": () => importKwsModel(body),
      "POST /voice-triggers/models/install": () => installModel(body),
      "POST /voice-triggers/models/install-external": () => installExternalModel(body),
      "POST /voice-triggers/models/cancel": () => ({ cancelled: true }),
      "GET /voice-triggers": () => clone(triggers),
      "POST /voice-triggers": () => createTrigger(body),
      "POST /voice-triggers/simulate": () => simulateTrigger(body),
      "GET /voice-triggers/history": () => paginate(history, new URLSearchParams(query)),
    };

    const route = routes[`${method} ${pathname}`];

    if (route) {
      return route();
    }

    const result = handleDynamicRoute(pathname, method, body);

    if (result !== undefined) {
      return result;
    }

    throw new Error(`Mock não implementado: ${method} ${path}`);
  }

  return { handle };
}

function paginate(items: VoiceHistoryEntry[], query: URLSearchParams): VoiceHistoryPage {
  const page = Number(query.get("page") ?? 1);
  const limit = Number(query.get("limit") ?? 10);
  if (
    !Number.isSafeInteger(page) ||
    page < 1 ||
    !Number.isSafeInteger(limit) ||
    limit < 1 ||
    limit > 100
  )
    throw new Error("Paginação inválida");

  const totalPages = Math.ceil(items.length / limit);

  return {
    data: clone(items.slice((page - 1) * limit, page * limit)),
    meta: {
      page,
      limit,
      total: items.length,
      totalPages,
      hasNextPage: page < totalPages,
      hasPreviousPage: page > 1,
    },
  };
}

function escapeRegExp(value: string) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function matchPhrase(
  commandText: string,
  originalText: string,
  phrase: string,
  matchType: VoiceTrigger["matchType"],
): Record<string, string> | null {
  const normalizedPhrase = phrase.trim().toLocaleLowerCase("pt-BR");
  if (matchType === "exact") return commandText === normalizedPhrase ? {} : null;
  if (matchType === "contains")
    return commandText.includes(normalizedPhrase) || originalText.includes(normalizedPhrase)
      ? {}
      : null;

  const names: string[] = [];
  const source = escapeRegExp(normalizedPhrase).replace(
    /\\\{([a-zA-Z_][\w]*)\\\}/g,
    (_match, name: string) => {
      names.push(name);

      return "(.+?)";
    },
  );
  const matched = new RegExp(`^${source}$`, "i").exec(commandText);
  if (!matched) return null;

  return Object.fromEntries(names.map((name, index) => [name, matched[index + 1]?.trim() ?? ""]));
}

function interpolateParameters(
  parameters: VoiceTrigger["parameters"],
  captures: Record<string, string>,
): VoiceTrigger["parameters"] {
  return Object.fromEntries(
    Object.entries(parameters).map(([key, value]) => [
      key,
      typeof value === "string" ? interpolate(value, captures) : value,
    ]),
  );
}

function interpolate(value: string, parameters: Record<string, unknown>) {
  return value.replace(/\{([\w]+)\}/g, (match, key: string) => String(parameters[key] ?? match));
}

export const voiceTriggerMock = createVoiceTriggerMock();
