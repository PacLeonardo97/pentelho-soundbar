import {
  badRequestError,
  conflictError,
  errorResponse,
  forbiddenAdminError,
  idPathParam,
  jsonBody,
  jsonResponse,
  notFoundError,
  okResponse,
  paginationParameters,
  type RouteDocMap,
  unauthorizedError,
} from "./helpers.js";

const botStatusExample = {
  connected: true,
  channelId: "2",
  error: null,
};

const settingsExample = {
  botName: "Soundboard Bot",
  host: "teamspeak-server",
  port: 9987,
  channel: "Geral",
  volume: 50,
  musicVolume: 20,
  prefix: "!pentelho",
  maxUploadMb: 20,
  maxDurationSeconds: 300,
  ttsEnabled: false,
  ttsProvider: "",
  ttsLanguage: "pt-BR",
  musicEnabled: true,
  youtubeEnabled: true,
  youtubeMusicEnabled: true,
  spotifyEnabled: false,
  spotifyMarket: "BR",
  torrentEnabled: true,
  videoEnabled: true,
  videoLocalEnabled: true,
  videoYoutubeEnabled: true,
  videoMaxStorageSizeGb: 50,
};

const autoChannelSettingsExample = {
  enabled: true,
  idleTimeoutSeconds: 300,
  joinDelaySeconds: 30,
  pollIntervalSeconds: 5,
  disconnectWhenEmpty: true,
  selectionStrategy: "most_users",
  ignoredChannels: ["AFK"],
  ignoredUids: [],
  resumePlaybackOnReconnect: false,
};

const eventTriggerExample = {
  id: 1,
  event_type: "user.joined",
  target_uid: "abc123UID=",
  channel_id: "2",
  sound_id: 1,
  enabled: 1,
  created_at: "2026-12-01T10:00:00.000Z",
};

export const coreDocs: RouteDocMap = {
  // ── Health ───────────────────────────────────────────────────────────────
  "GET /api/health": {
    tags: ["Health"],
    public: true,
    summary: "Verificar saúde da API",
    description: "Endpoint público de liveness usado por Docker/monitoramento.",
    responses: {
      "200": okResponse("API em execução."),
    },
  },
  "GET /api/ready": {
    tags: ["Health"],
    public: true,
    summary: "Verificar prontidão da API e SQLite",
    description: "Endpoint público de readiness que valida conectividade com o banco SQLite.",
    responses: {
      "200": jsonResponse("Servidor pronto para receber requisições.", {
        ok: true,
        database: true,
      }),
      "500": errorResponse("Falha ao consultar o banco SQLite.", "SQLITE_CANTOPEN"),
    },
  },

  // ── Auth ─────────────────────────────────────────────────────────────────
  "POST /api/auth/login": {
    tags: ["Auth"],
    public: true,
    summary: "Realizar login e criar cookie de sessão",
    description:
      "Valida usuário e senha e define o cookie HTTP-only `sid` usado nas rotas protegidas.",
    requestBody: jsonBody(
      "Credenciais de acesso.",
      {
        type: "object",
        required: ["username", "password"],
        properties: {
          username: { type: "string", example: "admin" },
          password: { type: "string", format: "password", example: "sua-senha-segura" },
        },
      },
      { username: "admin", password: "sua-senha-segura" },
    ),
    responses: {
      "200": jsonResponse("Login realizado com sucesso. Define o cookie `sid`.", {
        username: "admin",
        role: "admin",
      }),
      "400": badRequestError("Dados inválidos"),
      "401": errorResponse("Usuário ou senha incorretos.", "Credenciais inválidas"),
    },
  },
  "POST /api/auth/logout": {
    tags: ["Auth"],
    summary: "Encerrar sessão atual",
    description: "Remove a sessão ativa no servidor e limpa o cookie `sid`.",
    responses: {
      "200": okResponse("Sessão encerrada com sucesso."),
      "401": unauthorizedError,
    },
  },
  "GET /api/auth/me": {
    tags: ["Auth"],
    summary: "Consultar sessão autenticada",
    description: "Retorna o identificador e o papel (`role`) do usuário da sessão atual.",
    responses: {
      "200": jsonResponse("Usuário autenticado.", { id: 1, role: "admin" }),
      "401": unauthorizedError,
    },
  },

  // ── TeamSpeak ────────────────────────────────────────────────────────────
  "GET /api/bot/status": {
    tags: ["TeamSpeak"],
    summary: "Consultar status da conexão do bot",
    description:
      "Retorna o estado atual da conexão de voz no TeamSpeak 6 e o tempo ativo em segundos.",
    responses: {
      "200": jsonResponse("Status atual do bot.", {
        ...botStatusExample,
        uptimeSeconds: 3642.5,
      }),
      "401": unauthorizedError,
    },
  },
  "POST /api/bot/connect": {
    tags: ["TeamSpeak"],
    summary: "Conectar o bot ao servidor TeamSpeak 6",
    description:
      "Inicia a conexão de voz com o servidor configurado e retoma a fila caso estivesse suspensa.",
    responses: {
      "200": jsonResponse("Bot conectado com sucesso.", botStatusExample),
      "401": unauthorizedError,
      "500": errorResponse("Falha ao conectar ao servidor TeamSpeak.", "TS_HOST não configurado", {
        missingHost: {
          summary: "TS_HOST não configurado",
          value: { error: "TS_HOST não configurado" },
        },
        timeout: {
          summary: "Servidor inacessível ou timeout",
          value: { error: "Timeout ao conectar ao servidor TeamSpeak" },
        },
      }),
    },
  },
  "POST /api/bot/disconnect": {
    tags: ["TeamSpeak"],
    summary: "Desconectar o bot do TeamSpeak 6",
    description:
      "Desconecta o bot manualmente, suspende o Auto-Channel e interrompe reproduções em andamento.",
    responses: {
      "200": jsonResponse("Bot desconectado.", {
        connected: false,
        channelId: null,
        error: null,
      }),
      "401": unauthorizedError,
    },
  },
  "POST /api/bot/reconnect": {
    tags: ["TeamSpeak"],
    summary: "Reconectar o bot ao TeamSpeak 6",
    description:
      "Encerra a conexão atual e estabelece uma nova conexão com o servidor configurado.",
    responses: {
      "200": jsonResponse("Bot reconectado com sucesso.", botStatusExample),
      "401": unauthorizedError,
      "500": errorResponse("Falha ao reconectar ao servidor TeamSpeak.", "Falha na reconexão"),
    },
  },
  "POST /api/bot/join": {
    tags: ["TeamSpeak"],
    summary: "Mover o bot para um canal específico",
    description: "Move o cliente de voz do bot para o `channelId` informado.",
    requestBody: jsonBody(
      "Identificador numérico do canal de destino.",
      {
        type: "object",
        required: ["channelId"],
        properties: {
          channelId: { type: "string", pattern: "^\\d+$", example: "5" },
        },
      },
      { channelId: "5" },
    ),
    responses: {
      "200": jsonResponse("Bot movido para o canal.", {
        connected: true,
        channelId: "5",
        error: null,
      }),
      "400": badRequestError("channelId: Invalid string"),
      "401": unauthorizedError,
      "500": errorResponse(
        "Falha ao entrar no canal (permissão ou bot desconectado).",
        "Bot desconectado",
      ),
    },
  },
  "POST /api/bot/leave": {
    tags: ["TeamSpeak"],
    summary: "Retornar o bot ao canal padrão",
    description: "Move o bot de volta para o canal configurado em `settings.channel`.",
    responses: {
      "200": jsonResponse("Bot movido para o canal padrão.", botStatusExample),
      "401": unauthorizedError,
      "409": conflictError("Canal padrão indisponível"),
    },
  },
  "GET /api/teamspeak/channels": {
    tags: ["TeamSpeak"],
    summary: "Listar canais do servidor TeamSpeak",
    description: "Retorna todos os canais conhecidos na sessão atual do bot.",
    responses: {
      "200": jsonResponse("Lista de canais.", [
        { id: "1", name: "Lobby" },
        { id: "2", name: "Geral" },
      ]),
      "401": unauthorizedError,
    },
  },
  "GET /api/teamspeak/users": {
    tags: ["TeamSpeak"],
    summary: "Listar usuários conectados no TeamSpeak",
    description: "Retorna os clientes visíveis nos canais em que o bot está inscrito.",
    responses: {
      "200": jsonResponse("Lista de usuários online.", [
        { id: "12", name: "Leonardo", channelId: "2" },
        { id: "15", name: "Marina", channelId: "2" },
      ]),
      "401": unauthorizedError,
    },
  },

  // ── Settings ─────────────────────────────────────────────────────────────
  "GET /api/settings": {
    tags: ["Settings"],
    summary: "Consultar configurações gerais",
    description:
      "Retorna todas as preferências persistidas do bot, limites operacionais e endereço de conexão (nunca expõe credenciais).",
    responses: {
      "200": jsonResponse("Configurações atuais.", settingsExample),
      "401": unauthorizedError,
    },
  },
  "PATCH /api/settings": {
    tags: ["Settings"],
    summary: "Atualizar configurações gerais (admin)",
    description:
      "Atualiza parcialmente qualquer preferência editável, limites operacionais (`maxUploadMb`, `maxDurationSeconds`) ou `host`/`port`. Requer papel `admin` e rejeita credenciais ou chaves desconhecidas.",
    requestBody: jsonBody(
      "Campos a atualizar (atualização parcial).",
      {
        type: "object",
        additionalProperties: false,
        properties: {
          botName: { type: "string", minLength: 1, maxLength: 100 },
          host: { type: "string", maxLength: 255 },
          port: { type: "integer", minimum: 1, maximum: 65535 },
          channel: { type: "string", maxLength: 200 },
          prefix: { type: "string", minLength: 1, maxLength: 50 },
          volume: { type: "integer", minimum: 0, maximum: 100 },
          musicVolume: { type: "integer", minimum: 0, maximum: 100 },
          maxUploadMb: { type: "integer", minimum: 1, maximum: 2048 },
          maxDurationSeconds: { type: "integer", minimum: 1, maximum: 86400 },
          videoMaxStorageSizeGb: { type: "integer", minimum: 1, maximum: 100000 },
          ttsEnabled: { type: "boolean" },
          ttsProvider: { type: "string", maxLength: 100 },
          ttsLanguage: { type: "string", minLength: 1, maxLength: 30 },
          musicEnabled: { type: "boolean" },
          youtubeEnabled: { type: "boolean" },
          youtubeMusicEnabled: { type: "boolean" },
          spotifyEnabled: { type: "boolean" },
          spotifyMarket: { type: "string", pattern: "^[A-Z]{2}$" },
          torrentEnabled: { type: "boolean" },
          videoEnabled: { type: "boolean" },
          videoLocalEnabled: { type: "boolean" },
          videoYoutubeEnabled: { type: "boolean" },
        },
      },
      {
        botName: "SoundBot",
        prefix: "!pentelho",
        volume: 60,
        musicVolume: 25,
        torrentEnabled: true,
        videoEnabled: true,
      },
    ),
    responses: {
      "200": jsonResponse("Configurações atualizadas e persistidas.", {
        ...settingsExample,
        botName: "SoundBot",
        volume: 60,
        musicVolume: 25,
      }),
      "400": errorResponse(
        "Valor fora dos limites ou chave desconhecida/proibida.",
        'Unrecognized key: "JWT_SECRET"',
        {
          invalidRange: {
            summary: "Valor fora do intervalo",
            value: { error: "volume: Too big: expected number to be <=100" },
          },
          forbiddenKey: {
            summary: "Chave secreta ou desconhecida rejeitada",
            value: { error: 'Unrecognized key: "JWT_SECRET"' },
          },
        },
      ),
      "401": unauthorizedError,
      "403": forbiddenAdminError,
    },
  },
  "GET /api/auto-channel/settings": {
    tags: ["Settings"],
    summary: "Consultar configurações do Auto-Channel",
    description:
      "Retorna as regras de movimentação automática de canais e desconexão por inatividade.",
    responses: {
      "200": jsonResponse("Configurações atuais do Auto-Channel.", autoChannelSettingsExample),
      "401": unauthorizedError,
    },
  },
  "PATCH /api/auto-channel/settings": {
    tags: ["Settings"],
    summary: "Atualizar configurações do Auto-Channel (admin)",
    description:
      "Substitui e aplica imediatamente as regras de gerenciamento automático de canais.",
    requestBody: jsonBody(
      "Configuração completa do Auto-Channel.",
      {
        type: "object",
        required: [
          "enabled",
          "idleTimeoutSeconds",
          "joinDelaySeconds",
          "pollIntervalSeconds",
          "disconnectWhenEmpty",
          "selectionStrategy",
          "ignoredChannels",
          "ignoredUids",
          "resumePlaybackOnReconnect",
        ],
        properties: {
          enabled: { type: "boolean" },
          idleTimeoutSeconds: { type: "integer", minimum: 10, maximum: 86400 },
          joinDelaySeconds: { type: "integer", minimum: 0, maximum: 3600 },
          pollIntervalSeconds: { type: "integer", minimum: 1, maximum: 3600 },
          disconnectWhenEmpty: { type: "boolean" },
          selectionStrategy: { type: "string", enum: ["most_users", "first_available"] },
          ignoredChannels: { type: "array", items: { type: "string" } },
          ignoredUids: { type: "array", items: { type: "string" } },
          resumePlaybackOnReconnect: { type: "boolean" },
        },
      },
      autoChannelSettingsExample,
    ),
    responses: {
      "200": jsonResponse("Configurações do Auto-Channel salvas.", autoChannelSettingsExample),
      "400": badRequestError("idleTimeoutSeconds: Too small: expected number to be >=10"),
      "401": unauthorizedError,
      "403": forbiddenAdminError,
    },
  },
  "GET /api/auto-channel/status": {
    tags: ["Settings"],
    summary: "Consultar status em tempo real do Auto-Channel",
    description:
      "Informa estado da máquina de estados do Auto-Channel, contagem de usuários e temporizadores ativos.",
    responses: {
      "200": jsonResponse("Status atual do Auto-Channel.", {
        enabled: true,
        state: "CONNECTED",
        channelId: "2",
        channelName: "Geral",
        channelUsers: 3,
        serverUsers: 5,
        channelChangeAt: null,
        disconnectAt: null,
        reconnectAt: null,
        nextTarget: null,
        lastReason: "Usuários presentes no canal",
      }),
      "401": unauthorizedError,
    },
  },

  // ── History ──────────────────────────────────────────────────────────────
  "GET /api/history": {
    tags: ["History"],
    summary: "Listar histórico unificado (paginado)",
    description:
      "Retorna o histórico unificado de reproduções de sons, músicas e vídeos ordenado por `played_at DESC, id DESC, kind ASC`.",
    parameters: [
      ...paginationParameters,
      {
        name: "kind",
        in: "query",
        required: false,
        description: "Filtro opcional por tipo de mídia (`sound`, `music`, `video`).",
        schema: { type: "string", pattern: "^[a-z][a-z0-9_-]{0,49}$" },
        example: "video",
      },
    ],
    responses: {
      "200": jsonResponse("Página do histórico unificado.", {
        data: [
          {
            id: 42,
            entry_id: 42,
            kind: "video",
            title: "Big Buck Bunny",
            artist: null,
            requested_by: "admin",
            requested_name: "admin",
            source: "web",
            status: "completed",
            error_message: null,
            played_at: "2026-12-01T10:15:00.000Z",
            command_name: null,
            metadata: { provider: "torrent", video_id: "550e8400-e29b-41d4-a716-446655440000" },
          },
        ],
        meta: {
          page: 1,
          limit: 20,
          total: 42,
          totalPages: 3,
          hasNextPage: true,
          hasPreviousPage: false,
        },
      }),
      "400": badRequestError("Paginação inválida"),
      "401": unauthorizedError,
    },
  },

  // ── Events ───────────────────────────────────────────────────────────────
  "GET /api/events": {
    tags: ["Events"],
    summary: "Listar gatilhos de eventos do TeamSpeak",
    description:
      "Lista os gatilhos configurados para tocar sons quando usuários entram, saem ou mudam de canal.",
    responses: {
      "200": jsonResponse("Lista de gatilhos cadastrados.", [eventTriggerExample]),
      "401": unauthorizedError,
    },
  },
  "POST /api/events": {
    tags: ["Events"],
    summary: "Criar gatilho de evento",
    description: "Associa um som a um evento (`user.joined`, `user.left` ou `user.moved`).",
    requestBody: jsonBody(
      "Definição do gatilho de evento.",
      {
        type: "object",
        required: ["event_type", "sound_id"],
        properties: {
          event_type: { type: "string", enum: ["user.joined", "user.left", "user.moved"] },
          target_uid: { type: "string", description: "UID opcional do usuário alvo." },
          channel_id: { type: "string", description: "ID opcional do canal alvo." },
          sound_id: { type: "integer", minimum: 1 },
          enabled: { type: "boolean", default: true },
        },
      },
      {
        event_type: "user.joined",
        target_uid: "abc123UID=",
        channel_id: "2",
        sound_id: 1,
        enabled: true,
      },
    ),
    responses: {
      "200": jsonResponse("Gatilho criado com sucesso.", eventTriggerExample),
      "400": badRequestError("event_type: Invalid option"),
      "401": unauthorizedError,
    },
  },
  "PATCH /api/events/{id}": {
    tags: ["Events"],
    summary: "Atualizar gatilho de evento",
    description: "Atualiza parcialmente um gatilho de evento existente.",
    parameters: [idPathParam("ID numérico do gatilho de evento.")],
    requestBody: jsonBody(
      "Campos a atualizar.",
      {
        type: "object",
        properties: {
          event_type: { type: "string", enum: ["user.joined", "user.left", "user.moved"] },
          target_uid: { type: "string" },
          channel_id: { type: "string" },
          sound_id: { type: "integer", minimum: 1 },
          enabled: { type: "boolean" },
        },
      },
      { enabled: false },
    ),
    responses: {
      "200": jsonResponse("Gatilho atualizado.", { ...eventTriggerExample, enabled: 0 }),
      "400": badRequestError("Dados inválidos"),
      "401": unauthorizedError,
      "404": notFoundError("Evento não encontrado"),
    },
  },
  "DELETE /api/events/{id}": {
    tags: ["Events"],
    summary: "Excluir gatilho de evento",
    description: "Remove permanentemente um gatilho de evento pelo seu ID.",
    parameters: [idPathParam("ID numérico do gatilho de evento.")],
    responses: {
      "200": okResponse("Gatilho excluído."),
      "400": badRequestError("id: Invalid input"),
      "401": unauthorizedError,
    },
  },

  // ── Realtime ─────────────────────────────────────────────────────────────
  "GET /ws": {
    tags: ["Realtime"],
    summary: "Conectar ao WebSocket de eventos em tempo real",
    description:
      "Upgrade WebSocket autenticado via cookie `sid`. Envia eventos JSON no formato `{ type, payload, at }` (`bot.status`, `auto_channel.status`, `playback.*`, `queue.updated`, `video:*`, `history.updated`, `settings.updated`). Conexões não autenticadas são encerradas com código `1008` (`unauthorized`).",
    responses: {
      "101": jsonResponse("Conexão WebSocket estabelecida (Switching Protocols).", {
        type: "bot.status",
        payload: botStatusExample,
        at: "2026-12-01T10:00:00.000Z",
      }),
      "401": unauthorizedError,
    },
  },
};
