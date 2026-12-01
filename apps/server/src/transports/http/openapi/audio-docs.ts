import {
  badRequestError,
  conflictError,
  errorResponse,
  idPathParam,
  jsonBody,
  jsonResponse,
  multipartFileBody,
  notFoundError,
  okResponse,
  paginationParameters,
  type RouteDocMap,
  unauthorizedError,
  unavailableError,
  uuidPathParam,
} from "./helpers.js";

const soundExample = {
  id: 1,
  name: "Buzina",
  original_filename: "buzina.mp3",
  stored_filename: "550e8400-e29b-41d4-a716-446655440000.mp3",
  file_path: "550e8400-e29b-41d4-a716-446655440000.mp3",
  mime_type: "audio/mpeg",
  size_bytes: 124800,
  duration_ms: 1850,
  volume: 50,
  created_at: "2026-12-01T10:00:00.000Z",
  updated_at: "2026-12-01T10:00:00.000Z",
};

const commandExample = {
  id: 1,
  name: "Buzina",
  description: "Toca a buzina no canal",
  trigger: "buzina",
  sound_id: 1,
  enabled: 1,
  cooldown_seconds: 5,
  permission: "all",
  created_at: "2026-12-01T10:00:00.000Z",
  updated_at: "2026-12-01T10:00:00.000Z",
};

const musicTrackExample = {
  id: 10,
  provider: "youtube",
  providerId: "dQw4w9WgXcQ",
  title: "Love Is Gone",
  artist: "SLANDER",
  album: null,
  durationMs: 176000,
  thumbnail: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg",
  url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
  playable: true,
};

const unifiedQueueItemExample = {
  id: "550e8400-e29b-41d4-a716-446655440001",
  kind: "music",
  title: "Love Is Gone",
  provider: "youtube",
  durationMs: 176000,
  requestedBy: "web",
  requestedName: "admin",
  source: "web",
  soundId: 0,
  musicId: 10,
};

export const audioDocs: RouteDocMap = {
  // ── Soundboard ───────────────────────────────────────────────────────────
  "GET /api/sounds": {
    tags: ["Soundboard"],
    summary: "Listar todos os sons do Soundboard",
    description: "Retorna todos os efeitos sonoros cadastrados na biblioteca.",
    responses: {
      "200": jsonResponse("Lista de efeitos sonoros.", [soundExample]),
      "401": unauthorizedError,
    },
  },
  "POST /api/sounds": {
    tags: ["Soundboard"],
    summary: "Enviar novo efeito sonoro",
    description:
      "Faz upload multipart (`file`) de áudio `.mp3`, `.ogg`, `.wav`, `.flac` ou `.m4a`. O backend valida formato e duração via FFprobe antes de salvar.",
    requestBody: multipartFileBody("Arquivo de áudio no campo `file`."),
    responses: {
      "200": jsonResponse("Som enviado e catalogado com sucesso.", soundExample),
      "400": errorResponse("Arquivo ausente ou nome inválido.", "Arquivo obrigatório", {
        missingFile: { summary: "Sem arquivo", value: { error: "Arquivo obrigatório" } },
        invalidName: { summary: "Nome inválido", value: { error: "Nome de arquivo inválido" } },
      }),
      "401": unauthorizedError,
      "413": errorResponse(
        "Arquivo maior que o limite configurado.",
        "Arquivo excede o limite de upload",
      ),
      "422": errorResponse(
        "Formato não suportado ou duração acima do limite.",
        "Formato de áudio não suportado",
      ),
    },
  },
  "GET /api/sounds/{id}": {
    tags: ["Soundboard"],
    summary: "Buscar efeito sonoro por ID",
    description: "Retorna os metadados de um efeito sonoro específico.",
    parameters: [idPathParam("ID numérico do som.")],
    responses: {
      "200": jsonResponse("Metadados do som.", soundExample),
      "400": badRequestError("id: Invalid input"),
      "401": unauthorizedError,
      "404": notFoundError("Som não encontrado"),
    },
  },
  "PATCH /api/sounds/{id}": {
    tags: ["Soundboard"],
    summary: "Renomear ou ajustar volume de um som",
    description: "Atualiza `name` e/ou `volume` (0 a 100) do efeito sonoro.",
    parameters: [idPathParam("ID numérico do som.")],
    requestBody: jsonBody(
      "Campos editáveis do som.",
      {
        type: "object",
        properties: {
          name: { type: "string", minLength: 1, maxLength: 100 },
          volume: { type: "integer", minimum: 0, maximum: 100 },
        },
      },
      { name: "Buzina forte", volume: 80 },
    ),
    responses: {
      "200": jsonResponse("Som atualizado.", { ...soundExample, name: "Buzina forte", volume: 80 }),
      "400": badRequestError("volume: Too big: expected number to be <=100"),
      "401": unauthorizedError,
    },
  },
  "DELETE /api/sounds/{id}": {
    tags: ["Soundboard"],
    summary: "Excluir efeito sonoro",
    description:
      "Remove o registro e o arquivo físico do som. Rejeita exclusão com HTTP 409 se houver comandos ou eventos vinculados.",
    parameters: [idPathParam("ID numérico do som.")],
    responses: {
      "200": okResponse("Som excluído com sucesso."),
      "400": badRequestError("id: Invalid input"),
      "401": unauthorizedError,
      "404": notFoundError("Som não encontrado"),
      "409": conflictError("Som possui 1 comandos e 0 eventos associados"),
    },
  },
  "GET /api/sounds/{id}/stream": {
    tags: ["Soundboard"],
    summary: "Reproduzir prévia do som no navegador",
    description:
      "Faz streaming do arquivo de áudio armazenado com o `Content-Type` real detectado.",
    parameters: [idPathParam("ID numérico do som.")],
    responses: {
      "200": {
        description: "Stream binário do arquivo de áudio.",
        content: {
          "audio/mpeg": {
            schema: { type: "string", format: "binary" },
          },
        },
      },
      "400": badRequestError("id: Invalid input"),
      "401": unauthorizedError,
      "404": notFoundError("Som não encontrado"),
    },
  },

  // ── Commands ─────────────────────────────────────────────────────────────
  "GET /api/commands": {
    tags: ["Commands"],
    summary: "Listar comandos de chat cadastrados",
    description: "Retorna todos os comandos personalizados do chat do TeamSpeak.",
    responses: {
      "200": jsonResponse("Lista de comandos.", [commandExample]),
      "401": unauthorizedError,
    },
  },
  "POST /api/commands": {
    tags: ["Commands"],
    summary: "Criar comando de chat",
    description:
      "Cria um novo comando associado a um som. Se `trigger` não for informado, é gerado automaticamente a partir de `name`.",
    requestBody: jsonBody(
      "Dados do novo comando.",
      {
        type: "object",
        required: ["name", "sound_id"],
        properties: {
          name: { type: "string", minLength: 2, maxLength: 60 },
          description: { type: "string", maxLength: 200, default: "" },
          trigger: { type: "string", maxLength: 40 },
          sound_id: { type: "integer", minimum: 1 },
          enabled: { type: "boolean", default: true },
          cooldown_seconds: { type: "integer", minimum: 0, maximum: 3600, default: 3 },
          permission: { type: "string", default: "all" },
        },
      },
      {
        name: "Buzina",
        description: "Toca a buzina no canal",
        sound_id: 1,
        enabled: true,
        cooldown_seconds: 5,
      },
    ),
    responses: {
      "200": jsonResponse("Comando criado com sucesso.", commandExample),
      "400": badRequestError("name: Too small: expected string to have >=2 characters"),
      "401": unauthorizedError,
      "500": errorResponse(
        "Trigger duplicado ou som inexistente.",
        "UNIQUE constraint failed: commands.trigger",
      ),
    },
  },
  "GET /api/commands/{id}": {
    tags: ["Commands"],
    summary: "Buscar comando por ID",
    description: "Retorna o comando correspondente ao ID informado, ou `null` caso não exista.",
    parameters: [idPathParam("ID numérico do comando.")],
    responses: {
      "200": jsonResponse("Detalhes do comando.", commandExample),
      "400": badRequestError("id: Invalid input"),
      "401": unauthorizedError,
    },
  },
  "PATCH /api/commands/{id}": {
    tags: ["Commands"],
    summary: "Atualizar comando de chat",
    description: "Permite editar nome, trigger, som, cooldown ou ativar/desativar um comando.",
    parameters: [idPathParam("ID numérico do comando.")],
    requestBody: jsonBody(
      "Campos a alterar no comando.",
      {
        type: "object",
        properties: {
          name: { type: "string", minLength: 2, maxLength: 60 },
          description: { type: "string", maxLength: 200 },
          trigger: { type: "string", maxLength: 40 },
          sound_id: { type: "integer", minimum: 1 },
          enabled: { type: "boolean" },
          cooldown_seconds: { type: "integer", minimum: 0, maximum: 3600 },
          permission: { type: "string" },
        },
      },
      { enabled: false, cooldown_seconds: 10 },
    ),
    responses: {
      "200": jsonResponse("Comando atualizado.", {
        ...commandExample,
        enabled: 0,
        cooldown_seconds: 10,
      }),
      "400": badRequestError("Dados inválidos"),
      "401": unauthorizedError,
      "404": notFoundError("Comando não encontrado"),
    },
  },
  "DELETE /api/commands/{id}": {
    tags: ["Commands"],
    summary: "Excluir comando de chat",
    description: "Remove o comando especificado.",
    parameters: [idPathParam("ID numérico do comando.")],
    responses: {
      "200": okResponse("Comando excluído."),
      "400": badRequestError("id: Invalid input"),
      "401": unauthorizedError,
    },
  },
  "POST /api/commands/{id}/execute": {
    tags: ["Commands"],
    summary: "Testar/executar comando manualmente",
    description: "Enfileira o som vinculado ao comando para reprodução imediata no canal.",
    parameters: [idPathParam("ID numérico do comando.")],
    responses: {
      "200": jsonResponse("Comando executado e enfileirado.", {
        id: "550e8400-e29b-41d4-a716-446655440002",
        soundId: 1,
        requestedBy: "web",
        requestedName: "web",
        commandName: "Buzina",
        commandId: 1,
        source: "web",
      }),
      "400": badRequestError("id: Invalid input"),
      "401": unauthorizedError,
      "404": notFoundError("Comando não encontrado ou desativado"),
      "429": errorResponse("Comando ainda em período de cooldown.", "Comando em cooldown"),
    },
  },

  // ── Playback ─────────────────────────────────────────────────────────────
  "GET /api/playback/status": {
    tags: ["Playback"],
    summary: "Consultar estado atual do player de áudio",
    description: "Retorna item atual, progresso em ms, volumes, pausa e modo de repetição.",
    responses: {
      "200": jsonResponse("Estado atual do player de áudio.", {
        current: {
          id: "550e8400-e29b-41d4-a716-446655440001",
          soundId: 0,
          musicId: 10,
          title: "Love Is Gone",
          requestedBy: "web",
          source: "web",
        },
        progressMs: 42300,
        volume: 50,
        musicVolume: 20,
        paused: false,
        repeat: "off",
      }),
      "401": unauthorizedError,
    },
  },
  "GET /api/playback/queue": {
    tags: ["Playback"],
    summary: "Listar fila completa (formato direto)",
    description:
      "Retorna todos os itens da fila unificada (sons, músicas e vídeos). Para paginação, prefira `GET /api/queue`.",
    responses: {
      "200": jsonResponse("Itens atuais da fila.", [unifiedQueueItemExample]),
      "401": unauthorizedError,
    },
  },
  "POST /api/playback/play": {
    tags: ["Playback"],
    summary: "Tocar ou enfileirar um som do Soundboard",
    description:
      "Adiciona o som informado à fila unificada; inicia imediatamente se não houver mídia em reprodução.",
    requestBody: jsonBody(
      "ID do efeito sonoro a reproduzir.",
      {
        type: "object",
        required: ["soundId"],
        properties: { soundId: { type: "integer", minimum: 1, example: 1 } },
      },
      { soundId: 1 },
    ),
    responses: {
      "200": jsonResponse("Som enfileirado para reprodução.", {
        id: "550e8400-e29b-41d4-a716-446655440003",
        soundId: 1,
        requestedBy: "web",
        source: "web",
      }),
      "400": badRequestError("soundId: Expected integer"),
      "401": unauthorizedError,
      "404": notFoundError("Som não encontrado"),
      "409": conflictError("Fila de reprodução cheia"),
    },
  },
  "POST /api/playback/stop": {
    tags: ["Playback"],
    summary: "Parar reprodução atual (áudio ou vídeo)",
    description: "Interrompe a mídia em reprodução no momento e cancela o prefetch pendente.",
    responses: {
      "200": okResponse("Reprodução interrompida."),
      "401": unauthorizedError,
    },
  },
  "POST /api/playback/skip": {
    tags: ["Playback"],
    summary: "Pular para o próximo item da fila",
    description:
      "Avança para o próximo item na fila unificada, alternando entre áudio e vídeo automaticamente.",
    responses: {
      "200": okResponse("Avançado para o próximo item."),
      "401": unauthorizedError,
      "409": conflictError("Conecte o bot e pare o áudio antes de avançar a fila de vídeo"),
    },
  },
  "POST /api/playback/pause": {
    tags: ["Playback"],
    summary: "Pausar reprodução de áudio",
    description: "Pausa o pipeline de áudio ativo.",
    responses: {
      "200": jsonResponse("Estado de pausa atualizado.", { paused: true }),
      "401": unauthorizedError,
    },
  },
  "POST /api/playback/resume": {
    tags: ["Playback"],
    summary: "Retomar reprodução de áudio",
    description: "Retoma o pipeline de áudio pausado.",
    responses: {
      "200": jsonResponse("Estado de pausa atualizado.", { paused: false }),
      "401": unauthorizedError,
    },
  },
  "POST /api/playback/previous": {
    tags: ["Playback"],
    summary: "Voltar para o áudio anterior",
    description: "Reinsere o último áudio finalizado no topo da fila e o reproduz.",
    responses: {
      "200": okResponse("Reproduzindo áudio anterior."),
      "401": unauthorizedError,
      "500": errorResponse("Não há áudio anterior registrado.", "Nenhum áudio anterior"),
    },
  },
  "POST /api/playback/shuffle": {
    tags: ["Playback"],
    summary: "Embaralhar a fila de reprodução",
    description: "Embaralha aleatoriamente todos os itens pendentes na fila unificada.",
    responses: {
      "200": okResponse("Fila embaralhada."),
      "401": unauthorizedError,
    },
  },
  "POST /api/playback/repeat": {
    tags: ["Playback"],
    summary: "Alternar modo de repetição do áudio",
    description: "Alterna ciclicamente o modo de repetição entre `off` → `one` → `all`.",
    responses: {
      "200": jsonResponse("Novo modo de repetição.", { repeat: "one" }),
      "401": unauthorizedError,
    },
  },
  "POST /api/playback/seek": {
    tags: ["Playback"],
    summary: "Avançar ou retroceder posição do áudio (ms)",
    description: "Reposiciona a faixa atual para `positionMs` em milissegundos.",
    requestBody: jsonBody(
      "Nova posição em milissegundos.",
      {
        type: "object",
        required: ["positionMs"],
        properties: { positionMs: { type: "integer", minimum: 0, maximum: 86_400_000 } },
      },
      { positionMs: 60000 },
    ),
    responses: {
      "200": okResponse("Seek aplicado."),
      "400": badRequestError("positionMs: Too small: expected number to be >=0"),
      "401": unauthorizedError,
      "500": errorResponse("Nenhum áudio tocando ou posição inválida.", "Posição inválida"),
    },
  },
  "POST /api/playback/volume": {
    tags: ["Playback"],
    summary: "Alterar volume geral do Soundboard",
    description: "Ajusta e persiste o volume padrão dos efeitos sonoros (0 a 100).",
    requestBody: jsonBody(
      "Novo volume (0 a 100).",
      {
        type: "object",
        required: ["volume"],
        properties: { volume: { type: "integer", minimum: 0, maximum: 100 } },
      },
      { volume: 65 },
    ),
    responses: {
      "200": jsonResponse("Volume atualizado.", { volume: 65 }),
      "400": badRequestError("volume: Too big: expected number to be <=100"),
      "401": unauthorizedError,
    },
  },
  "DELETE /api/playback/queue": {
    tags: ["Playback"],
    summary: "Limpar toda a fila de reprodução",
    description: "Remove todos os itens pendentes da fila unificada e cancela prefetch ativo.",
    responses: {
      "200": okResponse("Fila limpa."),
      "401": unauthorizedError,
    },
  },
  "DELETE /api/playback/queue/{id}": {
    tags: ["Playback"],
    summary: "Remover item específico da fila",
    description: "Remove um item da fila unificada pelo UUID.",
    parameters: [uuidPathParam("UUID do item na fila.")],
    responses: {
      "200": okResponse("Item removido da fila."),
      "400": badRequestError("id: Invalid UUID"),
      "401": unauthorizedError,
    },
  },

  // ── Queue (Unified) ──────────────────────────────────────────────────────
  "GET /api/queue": {
    tags: ["Queue"],
    summary: "Listar fila unificada (paginada)",
    description:
      "Retorna de forma paginada todos os itens na fila unificada (soundboard, música e vídeo) na ordem de reprodução.",
    parameters: paginationParameters,
    responses: {
      "200": jsonResponse("Página da fila unificada.", {
        data: [unifiedQueueItemExample],
        meta: {
          page: 1,
          limit: 20,
          total: 1,
          totalPages: 1,
          hasNextPage: false,
          hasPreviousPage: false,
        },
      }),
      "400": badRequestError("Paginação inválida"),
      "401": unauthorizedError,
    },
  },
  "PATCH /api/queue/reorder": {
    tags: ["Queue"],
    summary: "Reordenar fila unificada",
    description:
      "Reordena os itens da fila conforme o array completo de UUIDs e atualiza o prefetch caso o topo mude.",
    requestBody: jsonBody(
      "Lista completa de UUIDs na nova ordem desejada.",
      {
        type: "object",
        required: ["ids"],
        properties: {
          ids: {
            type: "array",
            maxItems: 1000,
            items: { type: "string", format: "uuid" },
          },
        },
      },
      {
        ids: ["550e8400-e29b-41d4-a716-446655440002", "550e8400-e29b-41d4-a716-446655440001"],
      },
    ),
    responses: {
      "200": okResponse("Fila reordenada."),
      "400": badRequestError("ids: Invalid UUID"),
      "401": unauthorizedError,
      "409": conflictError("A fila mudou; atualize antes de reordenar"),
    },
  },
  "POST /api/queue/shuffle": {
    tags: ["Queue"],
    summary: "Embaralhar fila unificada",
    description: "Reordena aleatoriamente os itens da fila unificada e sincroniza o prefetch.",
    responses: {
      "200": okResponse("Fila embaralhada."),
      "401": unauthorizedError,
    },
  },
  "DELETE /api/queue": {
    tags: ["Queue"],
    summary: "Limpar fila unificada",
    description: "Remove todos os itens pendentes (sons, músicas e vídeos) e cancela o prefetch.",
    responses: {
      "200": okResponse("Fila limpa."),
      "401": unauthorizedError,
    },
  },
  "DELETE /api/queue/{id}": {
    tags: ["Queue"],
    summary: "Remover item da fila unificada",
    description:
      "Remove um item da fila pelo UUID e atualiza o prefetch se era o primeiro da fila.",
    parameters: [uuidPathParam("UUID do item na fila unificada.")],
    responses: {
      "200": okResponse("Item removido."),
      "400": badRequestError("id: Invalid UUID"),
      "401": unauthorizedError,
    },
  },

  // ── Music ────────────────────────────────────────────────────────────────
  "GET /api/music/search": {
    tags: ["Music"],
    summary: "Pesquisar músicas",
    description:
      "Pesquisa músicas por termo ou URL nos provedores habilitados (limite de 10 requisições por minuto).",
    parameters: [
      {
        name: "query",
        in: "query",
        required: true,
        description: "Nome da música, artista ou URL.",
        schema: { type: "string", minLength: 1, maxLength: 300 },
        example: "Love Is Gone",
      },
      {
        name: "provider",
        in: "query",
        required: false,
        description: "Provedor de busca.",
        schema: {
          type: "string",
          enum: ["all", "youtube", "youtube_music", "spotify"],
          default: "all",
        },
        example: "youtube",
      },
    ],
    responses: {
      "200": jsonResponse("Resultados da busca musical.", [musicTrackExample]),
      "400": badRequestError("query: Too small: expected string to have >=1 characters"),
      "401": unauthorizedError,
      "429": errorResponse("Limite de buscas excedido.", "Rate limit exceeded, retry in 1 minute"),
      "503": unavailableError("Music Player desativado"),
    },
  },
  "POST /api/music/resolve": {
    tags: ["Music"],
    summary: "Resolver metadados de uma URL musical",
    description: "Extrai e salva no catálogo local os metadados de uma URL suportada.",
    requestBody: jsonBody(
      "URL da faixa.",
      {
        type: "object",
        required: ["url"],
        properties: { url: { type: "string", format: "uri", maxLength: 500 } },
      },
      { url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ" },
    ),
    responses: {
      "200": jsonResponse("Faixa resolvida e catalogada.", musicTrackExample),
      "400": errorResponse("URL inválida ou provedor desabilitado.", "URL inválida", {
        invalidUrl: { summary: "URL inválida", value: { error: "URL inválida" } },
        providerUnavailable: {
          summary: "Provedor indisponível",
          value: { error: "Provedor indisponível" },
        },
      }),
      "401": unauthorizedError,
      "503": unavailableError("Music Player desativado"),
    },
  },
  "POST /api/music/import": {
    tags: ["Music"],
    summary: "Importar playlist externa",
    description: "Importa as faixas de uma URL de playlist do YouTube, YouTube Music ou Spotify.",
    requestBody: jsonBody(
      "URL da playlist a importar.",
      {
        type: "object",
        required: ["url"],
        properties: { url: { type: "string", format: "uri", maxLength: 500 } },
      },
      { url: "https://www.youtube.com/playlist?list=PL1234567890" },
    ),
    responses: {
      "200": jsonResponse("Playlist importada com sucesso.", {
        playlist: { id: 3, name: "Importada: youtube PL1234567890" },
        tracks: [musicTrackExample],
      }),
      "400": badRequestError("Provedor indisponível"),
      "401": unauthorizedError,
      "503": unavailableError("Music Player desativado"),
    },
  },
  "POST /api/music/queue": {
    tags: ["Music"],
    summary: "Adicionar música à fila unificada",
    description:
      "Resolve a URL reproduzível, registra a faixa e adiciona na fila unificada de reprodução.",
    requestBody: jsonBody(
      "URL reproduzível da faixa.",
      {
        type: "object",
        required: ["url"],
        properties: { url: { type: "string", format: "uri", maxLength: 500 } },
      },
      { url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ" },
    ),
    responses: {
      "200": jsonResponse("Música adicionada à fila.", {
        id: "550e8400-e29b-41d4-a716-446655440001",
        soundId: 0,
        musicId: 10,
        requestedBy: "web",
        requestedName: "admin",
        source: "web",
      }),
      "400": errorResponse(
        "URL inválida, provedor indisponível ou fonte não reproduzível (ex.: Spotify).",
        "Spotify fornece apenas metadados; selecione uma fonte de áudio autorizada",
      ),
      "401": unauthorizedError,
      "409": conflictError("Fila cheia"),
      "503": unavailableError("Music Player desativado"),
    },
  },
  "POST /api/music/volume": {
    tags: ["Music"],
    summary: "Alterar volume de música e vídeo",
    description: "Ajusta em tempo real e persiste o volume da música/vídeo (0 a 100).",
    requestBody: jsonBody(
      "Volume desejado (0 a 100).",
      {
        type: "object",
        required: ["volume"],
        properties: { volume: { type: "integer", minimum: 0, maximum: 100 } },
      },
      { volume: 30 },
    ),
    responses: {
      "200": jsonResponse("Volume da música atualizado.", { volume: 30 }),
      "400": badRequestError("volume: Too big: expected number to be <=100"),
      "401": unauthorizedError,
    },
  },
  "GET /api/music/playlists": {
    tags: ["Music"],
    summary: "Listar playlists salvas",
    description: "Retorna todas as playlists cadastradas pelo usuário.",
    responses: {
      "200": jsonResponse("Lista de playlists.", [{ id: 1, name: "Favoritas da call" }]),
      "401": unauthorizedError,
    },
  },
  "POST /api/music/playlists": {
    tags: ["Music"],
    summary: "Criar nova playlist",
    description: "Cria uma playlist vazia no banco local.",
    requestBody: jsonBody(
      "Nome da playlist.",
      {
        type: "object",
        required: ["name"],
        properties: { name: { type: "string", minLength: 1, maxLength: 100 } },
      },
      { name: "Clássicos da Call" },
    ),
    responses: {
      "200": jsonResponse("Playlist criada.", { id: 2, name: "Clássicos da Call" }),
      "400": badRequestError("name: Too small: expected string to have >=1 characters"),
      "401": unauthorizedError,
    },
  },
  "GET /api/music/playlists/{id}": {
    tags: ["Music"],
    summary: "Obter detalhes e faixas de uma playlist",
    description: "Retorna os dados da playlist e a lista ordenada de faixas salvas.",
    parameters: [idPathParam("ID numérico da playlist.")],
    responses: {
      "200": jsonResponse("Playlist e suas faixas.", {
        playlist: { id: 1, name: "Favoritas da call" },
        tracks: [musicTrackExample],
      }),
      "400": badRequestError("id: Invalid input"),
      "401": unauthorizedError,
      "404": notFoundError("Playlist não encontrada"),
    },
  },
  "POST /api/music/playlists/{id}/tracks": {
    tags: ["Music"],
    summary: "Adicionar faixa a uma playlist",
    description: "Vincula uma faixa já resolvida (`trackId`) ao final da playlist.",
    parameters: [idPathParam("ID numérico da playlist.")],
    requestBody: jsonBody(
      "ID da faixa a adicionar.",
      {
        type: "object",
        required: ["trackId"],
        properties: { trackId: { type: "integer", minimum: 1 } },
      },
      { trackId: 10 },
    ),
    responses: {
      "200": okResponse("Faixa adicionada à playlist."),
      "400": badRequestError("trackId: Expected integer"),
      "401": unauthorizedError,
      "404": notFoundError("Playlist ou faixa não encontrada"),
      "409": conflictError("Limite máximo de faixas na playlist atingido"),
    },
  },
  "DELETE /api/music/playlists/{id}": {
    tags: ["Music"],
    summary: "Excluir playlist",
    description: "Remove a playlist e seus vínculos de faixas.",
    parameters: [idPathParam("ID numérico da playlist.")],
    responses: {
      "200": okResponse("Playlist excluída."),
      "400": badRequestError("id: Invalid input"),
      "401": unauthorizedError,
      "404": notFoundError("Playlist não encontrada"),
    },
  },
  "GET /api/music/favorites": {
    tags: ["Music"],
    summary: "Listar músicas favoritas",
    description: "Retorna todas as faixas marcadas como favoritas.",
    responses: {
      "200": jsonResponse("Lista de faixas favoritas.", [musicTrackExample]),
      "401": unauthorizedError,
    },
  },
  "POST /api/music/favorites": {
    tags: ["Music"],
    summary: "Adicionar música aos favoritos",
    description: "Marca uma faixa do catálogo (`trackId`) como favorita.",
    requestBody: jsonBody(
      "ID da faixa a favoritar.",
      {
        type: "object",
        required: ["trackId"],
        properties: { trackId: { type: "integer", minimum: 1 } },
      },
      { trackId: 10 },
    ),
    responses: {
      "200": okResponse("Faixa adicionada aos favoritos."),
      "400": badRequestError("trackId: Expected integer"),
      "401": unauthorizedError,
      "404": notFoundError("Faixa não encontrada"),
    },
  },
  "DELETE /api/music/favorites/{id}": {
    tags: ["Music"],
    summary: "Remover música dos favoritos",
    description: "Remove a faixa informada da lista de favoritos.",
    parameters: [idPathParam("ID numérico da faixa (`trackId`).")],
    responses: {
      "200": okResponse("Faixa removida dos favoritos."),
      "400": badRequestError("id: Invalid input"),
      "401": unauthorizedError,
    },
  },
  "GET /api/music/history": {
    tags: ["Music"],
    summary: "Listar histórico recente de músicas",
    description: "Retorna os registros recentes de reprodução de músicas.",
    responses: {
      "200": jsonResponse("Histórico musical.", [
        {
          id: 5,
          title: "Love Is Gone",
          artist: "SLANDER",
          requested_by: "web",
          status: "completed",
          played_at: "2026-12-01T10:12:00.000Z",
        },
      ]),
      "401": unauthorizedError,
    },
  },
};
