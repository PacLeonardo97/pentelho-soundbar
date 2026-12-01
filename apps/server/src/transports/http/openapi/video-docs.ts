import type { OpenAPIV3 } from "openapi-types";

import {
  badRequestError,
  conflictError,
  errorResponse,
  jsonBody,
  jsonBodyExamples,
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

const videoItemExample = {
  id: "550e8400-e29b-41d4-a716-446655440010",
  provider: "local",
  title: "Big Buck Bunny",
  description: "Vídeo de demonstração",
  thumbnailUrl: "/api/videos/550e8400-e29b-41d4-a716-446655440010/thumbnail",
  duration: 596,
  width: 1280,
  height: 720,
  fps: 30,
  sizeBytes: 4290372,
  createdAt: "2026-12-01T10:00:00.000Z",
};

const videoPlayerStatusExample = {
  state: "PLAYING",
  available: true,
  currentVideo: videoItemExample,
  position: 45.2,
  duration: 596,
  volume: 20,
  viewers: 3,
  resolution: "1280x720",
  fps: 30,
  bitrateKbps: 2000,
  seekable: true,
  repeat: "off",
};

const videoInputSchema: OpenAPIV3.SchemaObject = {
  oneOf: [
    {
      type: "object",
      required: ["videoId"],
      additionalProperties: false,
      properties: {
        provider: { type: "string", enum: ["local"] },
        videoId: { type: "string", format: "uuid" },
      },
    },
    {
      type: "object",
      required: ["provider", "sourceUrl"],
      additionalProperties: false,
      properties: {
        provider: { type: "string", enum: ["youtube"] },
        sourceUrl: { type: "string", format: "uri", maxLength: 2048 },
      },
    },
    {
      type: "object",
      required: ["provider", "videoId"],
      additionalProperties: false,
      properties: {
        provider: { type: "string", enum: ["torrent"] },
        videoId: { type: "string", format: "uuid" },
      },
    },
    {
      type: "object",
      required: ["provider", "resolutionId", "fileIndex"],
      additionalProperties: false,
      properties: {
        provider: { type: "string", enum: ["torrent"] },
        resolutionId: { type: "string", format: "uuid" },
        fileIndex: { type: "integer", minimum: 0 },
        title: { type: "string", minLength: 1, maxLength: 200 },
        description: { type: "string", maxLength: 5000 },
      },
    },
  ],
};

const videoInputExamples = {
  local: {
    summary: "Vídeo da biblioteca local",
    value: { provider: "local", videoId: "550e8400-e29b-41d4-a716-446655440010" },
  },
  youtube: {
    summary: "Vídeo do YouTube",
    value: { provider: "youtube", sourceUrl: "https://www.youtube.com/watch?v=aqz-KE-bpKQ" },
  },
  torrentNew: {
    summary: "Arquivo de uma resolução Torrent",
    value: {
      provider: "torrent",
      resolutionId: "550e8400-e29b-41d4-a716-446655440020",
      fileIndex: 0,
      title: "Big Buck Bunny (Torrent)",
    },
  },
  torrentExisting: {
    summary: "Referência Torrent salva (ex.: reexecução do histórico)",
    value: { provider: "torrent", videoId: "550e8400-e29b-41d4-a716-446655440030" },
  },
};

export const videoDocs: RouteDocMap = {
  // ── Videos (Library & Search) ────────────────────────────────────────────
  "GET /api/videos": {
    tags: ["Videos"],
    summary: "Listar vídeos da biblioteca local (paginado)",
    description: "Retorna os vídeos locais disponíveis para transmissão.",
    parameters: paginationParameters,
    responses: {
      "200": jsonResponse("Página de vídeos locais.", {
        data: [videoItemExample],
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
  "GET /api/videos/search": {
    tags: ["Videos"],
    summary: "Pesquisar vídeos (local ou YouTube)",
    description: "Busca vídeos na biblioteca local ou diretamente no YouTube de forma paginada.",
    parameters: [
      {
        name: "q",
        in: "query",
        required: true,
        description: "Termo de busca ou URL do YouTube.",
        schema: { type: "string", minLength: 1, maxLength: 200 },
        example: "Big Buck Bunny",
      },
      {
        name: "provider",
        in: "query",
        required: false,
        description: "Origem da pesquisa (`local` ou `youtube`).",
        schema: { type: "string", enum: ["local", "youtube"], default: "local" },
        example: "youtube",
      },
      ...paginationParameters,
    ],
    responses: {
      "200": jsonResponse("Resultados paginados da busca de vídeo.", {
        data: [videoItemExample],
        meta: {
          page: 1,
          limit: 20,
          total: 1,
          totalPages: 1,
          hasNextPage: false,
          hasPreviousPage: false,
        },
      }),
      "400": badRequestError("q: Too small: expected string to have >=1 characters"),
      "401": unauthorizedError,
      "502": errorResponse(
        "Falha ao consultar o YouTube via yt-dlp.",
        "Não foi possível acessar o vídeo no YouTube; verifique a disponibilidade e o yt-dlp",
      ),
      "503": unavailableError("Vídeos do YouTube desativados"),
    },
  },
  "POST /api/videos/upload": {
    tags: ["Videos"],
    summary: "Enviar vídeo para a biblioteca local",
    description:
      "Faz upload multipart (`file`) de vídeo MP4, MKV, WebM, MOV ou AVI, extrai metadados via FFprobe e gera thumbnail.",
    requestBody: multipartFileBody("Arquivo de vídeo no campo `file`."),
    responses: {
      "200": jsonResponse("Vídeo enviado e catalogado.", videoItemExample),
      "400": badRequestError("Arquivo obrigatório"),
      "401": unauthorizedError,
      "413": errorResponse("Arquivo excede o limite de upload de vídeo.", "Request file too large"),
      "422": errorResponse(
        "Arquivo não é um vídeo válido.",
        "Arquivo de vídeo inválido ou corrompido",
      ),
      "503": unavailableError("Biblioteca de vídeos desativada"),
      "507": errorResponse("Armazenamento insuficiente.", "Falha no armazenamento de vídeos"),
    },
  },
  "GET /api/videos/{id}": {
    tags: ["Videos"],
    summary: "Obter vídeo local por UUID",
    description: "Retorna os metadados completos de um vídeo armazenado na biblioteca local.",
    parameters: [uuidPathParam("UUID do vídeo local.")],
    responses: {
      "200": jsonResponse("Metadados do vídeo.", videoItemExample),
      "400": badRequestError("id: Invalid UUID"),
      "401": unauthorizedError,
      "404": notFoundError("Vídeo não encontrado"),
      "503": unavailableError("Biblioteca de vídeos desativada"),
    },
  },
  "PATCH /api/videos/{id}": {
    tags: ["Videos"],
    summary: "Editar título ou descrição de vídeo local",
    description: "Atualiza `title` e/ou `description` de um vídeo da biblioteca local.",
    parameters: [uuidPathParam("UUID do vídeo local.")],
    requestBody: jsonBody(
      "Campos editáveis do vídeo.",
      {
        type: "object",
        additionalProperties: false,
        properties: {
          title: { type: "string", minLength: 1, maxLength: 200 },
          description: { type: "string", maxLength: 5000 },
        },
      },
      { title: "Big Buck Bunny (HD)", description: "Curta open-source da Blender Foundation" },
    ),
    responses: {
      "200": jsonResponse("Vídeo atualizado.", {
        ...videoItemExample,
        title: "Big Buck Bunny (HD)",
        description: "Curta open-source da Blender Foundation",
      }),
      "400": badRequestError("title: Too small: expected string to have >=1 characters"),
      "401": unauthorizedError,
      "404": notFoundError("Vídeo não encontrado"),
      "503": unavailableError("Biblioteca de vídeos desativada"),
    },
  },
  "DELETE /api/videos/{id}": {
    tags: ["Videos"],
    summary: "Excluir vídeo da biblioteca local",
    description: "Exclui permanentemente o registro, o arquivo de vídeo e sua thumbnail.",
    parameters: [uuidPathParam("UUID do vídeo local.")],
    responses: {
      "200": okResponse("Vídeo excluído."),
      "400": badRequestError("id: Invalid UUID"),
      "401": unauthorizedError,
      "404": notFoundError("Vídeo não encontrado"),
      "503": unavailableError("Biblioteca de vídeos desativada"),
    },
  },
  "GET /api/videos/{id}/thumbnail": {
    tags: ["Videos"],
    summary: "Obter thumbnail JPEG do vídeo",
    description: "Retorna a miniatura `image/jpeg` gerada para o vídeo local.",
    parameters: [uuidPathParam("UUID do vídeo local.")],
    responses: {
      "200": {
        description: "Imagem JPEG da thumbnail.",
        content: {
          "image/jpeg": {
            schema: { type: "string", format: "binary" },
          },
        },
      },
      "400": badRequestError("id: Invalid UUID"),
      "401": unauthorizedError,
      "404": notFoundError("Thumbnail não encontrada"),
      "503": unavailableError("Biblioteca de vídeos desativada"),
    },
  },
  "GET /api/videos/history": {
    tags: ["Videos"],
    summary: "Listar histórico de vídeos (paginado)",
    description: "Retorna apenas as entradas de vídeo do histórico de reproduções.",
    parameters: paginationParameters,
    responses: {
      "200": jsonResponse("Página do histórico de vídeos.", {
        data: [
          {
            id: 42,
            video: videoItemExample,
            status: "completed",
            requestedBy: "admin",
            playedAt: "2026-12-01T10:15:00.000Z",
          },
        ],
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

  // ── Video Player & Video Queue ───────────────────────────────────────────
  "GET /api/videos/player": {
    tags: ["Video Player"],
    summary: "Consultar estado atual do player de vídeo",
    description:
      "Retorna estado (`IDLE`, `RESOLVING`, `CONNECTING`, `BUFFERING`, `PLAYING`, `PAUSED`, `STOPPING`, `ERROR`), vídeo atual, posição, viewers e repetição.",
    responses: {
      "200": jsonResponse("Estado atual do player de vídeo.", videoPlayerStatusExample),
      "401": unauthorizedError,
    },
  },
  "POST /api/videos/player/play": {
    tags: ["Video Player"],
    summary: "Iniciar transmissão de vídeo",
    description:
      "Inicia imediatamente a transmissão de vídeo local, YouTube ou Torrent. Se um áudio já estiver tocando, o vídeo é adicionado automaticamente à fila unificada.",
    requestBody: jsonBodyExamples(
      "Identificação do vídeo conforme o provedor.",
      videoInputSchema,
      videoInputExamples,
    ),
    responses: {
      "200": jsonResponse("Transmissão iniciada ou vídeo enfileirado.", videoPlayerStatusExample),
      "400": badRequestError("URL do YouTube inválida"),
      "401": unauthorizedError,
      "404": notFoundError("Vídeo não encontrado"),
      "409": errorResponse(
        "Já existe uma transmissão ativa ou o bot não está conectado com suporte a vídeo.",
        "Já existe uma transmissão; adicione o vídeo à fila",
        {
          alreadyPlaying: {
            summary: "Transmissão já ativa",
            value: { error: "Já existe uma transmissão; adicione o vídeo à fila" },
          },
          notConnected: {
            summary: "Bot desconectado",
            value: { error: "Conecte o bot após habilitar VIDEO_ENABLED=true" },
          },
        },
      ),
      "410": errorResponse(
        "Resolução de torrent expirada.",
        "Resolução expirada; busque as informações novamente",
      ),
      "422": errorResponse(
        "Mídia incompatível, live ou protegida por DRM.",
        "Apenas vídeos gravados, acessíveis e sem DRM são suportados",
      ),
      "503": unavailableError(
        "Ative VIDEO_ENABLED=true e reinicie o backend para usar o cliente com suporte a screen sharing.",
      ),
    },
  },
  "POST /api/videos/player/pause": {
    tags: ["Video Player"],
    summary: "Pausar transmissão de vídeo",
    description: "Pausa o envio de quadros do vídeo em reprodução.",
    responses: {
      "200": jsonResponse("Vídeo pausado.", { ...videoPlayerStatusExample, state: "PAUSED" }),
      "401": unauthorizedError,
      "409": conflictError("Nenhum vídeo em reprodução"),
    },
  },
  "POST /api/videos/player/resume": {
    tags: ["Video Player"],
    summary: "Retomar transmissão de vídeo pausada",
    description: "Retoma o envio de quadros do vídeo pausado.",
    responses: {
      "200": jsonResponse("Vídeo retomado.", videoPlayerStatusExample),
      "401": unauthorizedError,
      "409": conflictError("Nenhum vídeo pausado"),
    },
  },
  "POST /api/videos/player/stop": {
    tags: ["Video Player"],
    summary: "Parar transmissão de vídeo",
    description: "Encerra a publicação WebRTC, fecha torrent/FFmpeg ativos e cancela o prefetch.",
    responses: {
      "200": jsonResponse("Transmissão encerrada.", {
        ...videoPlayerStatusExample,
        state: "IDLE",
        currentVideo: null,
        position: 0,
        duration: null,
        viewers: 0,
        seekable: false,
      }),
      "401": unauthorizedError,
    },
  },
  "POST /api/videos/player/seek": {
    tags: ["Video Player"],
    summary: "Reposicionar linha do tempo do vídeo (segundos)",
    description:
      "Avança ou retrocede o vídeo em transmissão para `position` (em segundos) mantendo o peer WebRTC.",
    requestBody: jsonBody(
      "Nova posição em segundos.",
      {
        type: "object",
        required: ["position"],
        additionalProperties: false,
        properties: { position: { type: "number", minimum: 0, example: 120 } },
      },
      { position: 120 },
    ),
    responses: {
      "200": jsonResponse("Seek realizado.", { ...videoPlayerStatusExample, position: 120 }),
      "400": badRequestError("Posição fora da duração do vídeo"),
      "401": unauthorizedError,
      "409": conflictError("Nenhum vídeo disponível para seek"),
    },
  },
  "POST /api/videos/player/volume": {
    tags: ["Video Player"],
    summary: "Ajustar volume do vídeo em tempo real",
    description:
      "Altera o volume do áudio do vídeo (0 a 100) sem reiniciar a transmissão e sincroniza com `musicVolume`.",
    requestBody: jsonBody(
      "Volume desejado (0 a 100).",
      {
        type: "object",
        required: ["volume"],
        additionalProperties: false,
        properties: { volume: { type: "integer", minimum: 0, maximum: 100 } },
      },
      { volume: 40 },
    ),
    responses: {
      "200": jsonResponse("Volume atualizado.", { ...videoPlayerStatusExample, volume: 40 }),
      "400": badRequestError("Volume deve estar entre 0 e 100"),
      "401": unauthorizedError,
      "409": conflictError("Operação de vídeo em andamento"),
    },
  },
  "POST /api/videos/player/next": {
    tags: ["Video Player"],
    summary: "Avançar para o próximo item da fila",
    description:
      "Encerra o vídeo atual e inicia o próximo item da fila unificada (vídeo, música ou soundboard), consumindo o prefetch quando disponível.",
    responses: {
      "200": jsonResponse("Avanço executado.", videoPlayerStatusExample),
      "401": unauthorizedError,
      "409": conflictError("Conecte o bot e pare o áudio antes de avançar a fila de vídeo"),
    },
  },
  "POST /api/videos/player/previous": {
    tags: ["Video Player"],
    summary: "Reproduzir vídeo anterior",
    description: "Reinsere o vídeo atual no topo da fila e reproduz o vídeo anterior.",
    responses: {
      "200": jsonResponse("Vídeo anterior iniciado.", videoPlayerStatusExample),
      "401": unauthorizedError,
      "409": conflictError("Nenhum vídeo anterior"),
    },
  },
  "POST /api/videos/player/shuffle": {
    tags: ["Video Player"],
    summary: "Embaralhar fila a partir do módulo de vídeo",
    description: "Embaralha a fila unificada e sincroniza o prefetch do novo topo.",
    responses: {
      "200": okResponse("Fila embaralhada."),
      "401": unauthorizedError,
    },
  },
  "POST /api/videos/player/repeat": {
    tags: ["Video Player"],
    summary: "Definir ou alternar repetição de vídeo",
    description:
      "Define explicitamente `off`, `one` ou `all`, ou alterna para o próximo modo se o corpo for omitido.",
    requestBody: jsonBody(
      "Modo de repetição opcional.",
      {
        type: "object",
        additionalProperties: false,
        properties: { repeat: { type: "string", enum: ["off", "one", "all"] } },
      },
      { repeat: "all" },
      false,
    ),
    responses: {
      "200": jsonResponse("Modo de repetição atualizado.", {
        ...videoPlayerStatusExample,
        repeat: "all",
      }),
      "400": badRequestError("repeat: Invalid option"),
      "401": unauthorizedError,
    },
  },
  "GET /api/videos/queue": {
    tags: ["Video Player"],
    summary: "Listar fila de vídeos (paginada)",
    description:
      "Retorna de forma paginada os vídeos presentes na fila unificada. Para ver todos os tipos de mídia, use `GET /api/queue`.",
    parameters: paginationParameters,
    responses: {
      "200": jsonResponse("Página da fila de vídeos.", {
        data: [
          {
            id: "550e8400-e29b-41d4-a716-446655440015",
            video: videoItemExample,
            request: { requestedBy: "admin", requestedName: "admin", source: "web" },
          },
        ],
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
  "POST /api/videos/queue": {
    tags: ["Video Player"],
    summary: "Adicionar vídeo à fila unificada",
    description:
      "Adiciona um vídeo local, YouTube ou Torrent à fila unificada; inicia imediatamente se nada estiver tocando e o bot puder transmitir.",
    requestBody: jsonBodyExamples(
      "Vídeo a enfileirar conforme provedor.",
      videoInputSchema,
      videoInputExamples,
    ),
    responses: {
      "200": jsonResponse("Vídeo enfileirado.", {
        id: "550e8400-e29b-41d4-a716-446655440015",
        video: videoItemExample,
        request: { requestedBy: "admin", requestedName: "admin", source: "web" },
      }),
      "400": badRequestError("Selecione um arquivo de vídeo válido"),
      "401": unauthorizedError,
      "404": notFoundError("Vídeo não encontrado"),
      "409": conflictError("Fila de reprodução cheia"),
      "410": errorResponse(
        "Resolução de torrent expirada.",
        "Resolução expirada; busque as informações novamente",
      ),
      "503": unavailableError("Vídeos por torrent desativados nas configurações"),
    },
  },
  "PATCH /api/videos/queue/reorder": {
    tags: ["Video Player"],
    summary: "Reordenar fila a partir do módulo de vídeo",
    description: "Reordena os itens na fila unificada e atualiza o prefetch.",
    requestBody: jsonBody(
      "Array completo de UUIDs na nova ordem.",
      {
        type: "object",
        required: ["ids"],
        additionalProperties: false,
        properties: {
          ids: { type: "array", maxItems: 1000, items: { type: "string", format: "uuid" } },
        },
      },
      { ids: ["550e8400-e29b-41d4-a716-446655440015"] },
    ),
    responses: {
      "200": okResponse("Fila reordenada."),
      "400": badRequestError("ids: Invalid UUID"),
      "401": unauthorizedError,
      "409": conflictError("A fila mudou; atualize antes de reordenar"),
    },
  },
  "DELETE /api/videos/queue/{id}": {
    tags: ["Video Player"],
    summary: "Remover vídeo da fila",
    description: "Remove o item especificado da fila unificada.",
    parameters: [uuidPathParam("UUID do item na fila.")],
    responses: {
      "200": okResponse("Item removido da fila."),
      "400": badRequestError("id: Invalid UUID"),
      "401": unauthorizedError,
    },
  },
  "DELETE /api/videos/queue": {
    tags: ["Video Player"],
    summary: "Limpar fila a partir do módulo de vídeo",
    description: "Remove todos os itens pendentes da fila unificada.",
    responses: {
      "200": okResponse("Fila limpa."),
      "401": unauthorizedError,
    },
  },

  // ── Torrent ──────────────────────────────────────────────────────────────
  "POST /api/videos/torrent/resolve": {
    tags: ["Torrent"],
    summary: "Resolver metadados de um Magnet Link",
    description:
      "Valida o Magnet Link, obtém os metadados do swarm e retorna os arquivos de vídeo compatíveis de forma paginada (limite de 6 resoluções por minuto).",
    parameters: paginationParameters,
    requestBody: jsonBody(
      "Magnet Link BitTorrent v1 (BTIH).",
      {
        type: "object",
        required: ["magnet"],
        additionalProperties: false,
        properties: {
          magnet: { type: "string", minLength: 1, maxLength: 8192 },
        },
      },
      {
        magnet: "magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c&dn=Big+Buck+Bunny",
      },
    ),
    responses: {
      "200": jsonResponse("Metadados do torrent resolvidos.", {
        resolutionId: "550e8400-e29b-41d4-a716-446655440020",
        infoHash: "dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c",
        name: "Big Buck Bunny",
        totalBytes: 276134947,
        peers: 14,
        files: {
          data: [
            {
              index: 0,
              name: "Big Buck Bunny.mp4",
              path: "Big Buck Bunny/Big Buck Bunny.mp4",
              sizeBytes: 276134947,
            },
          ],
          meta: {
            page: 1,
            limit: 20,
            total: 1,
            totalPages: 1,
            hasNextPage: false,
            hasPreviousPage: false,
          },
        },
      }),
      "400": badRequestError("Magnet Link inválido; informe um link com hash btih válido"),
      "401": unauthorizedError,
      "409": conflictError("Já existe uma resolução de torrent em andamento"),
      "422": errorResponse(
        "Torrent não contém vídeos compatíveis.",
        "Torrent sem arquivos de vídeo compatíveis",
      ),
      "429": errorResponse(
        "Limite de resoluções excedido.",
        "Rate limit exceeded, retry in 1 minute",
      ),
      "503": unavailableError("Vídeos por torrent desativados nas configurações"),
      "504": errorResponse(
        "Tempo esgotado buscando peers/metadados.",
        "Tempo esgotado ao buscar metadados do torrent",
      ),
    },
  },
  "GET /api/videos/torrent/resolutions/{id}/files": {
    tags: ["Torrent"],
    summary: "Paginar arquivos de uma resolução Torrent",
    description:
      "Lista páginas adicionais de arquivos de vídeo de um `resolutionId` obtido em `POST /api/videos/torrent/resolve`.",
    parameters: [uuidPathParam("UUID da resolução (`resolutionId`)."), ...paginationParameters],
    responses: {
      "200": jsonResponse("Página de arquivos do torrent.", {
        data: [
          {
            index: 1,
            name: "Extra.mkv",
            path: "Extras/Extra.mkv",
            sizeBytes: 52428800,
          },
        ],
        meta: {
          page: 2,
          limit: 20,
          total: 25,
          totalPages: 2,
          hasNextPage: false,
          hasPreviousPage: true,
        },
      }),
      "400": badRequestError("Paginação inválida"),
      "401": unauthorizedError,
      "410": errorResponse(
        "Resolução expirada no cache temporário.",
        "Resolução expirada; busque as informações novamente",
      ),
      "503": unavailableError("Vídeos por torrent desativados nas configurações"),
    },
  },
};
