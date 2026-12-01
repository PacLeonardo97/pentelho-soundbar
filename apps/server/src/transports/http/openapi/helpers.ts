import type { OpenAPIV3 } from "openapi-types";

export type OperationDoc = {
  tags: string[];
  summary: string;
  description: string;
  public?: boolean;
  parameters?: OpenAPIV3.ParameterObject[];
  requestBody?: OpenAPIV3.RequestBodyObject;
  responses: Record<string, OpenAPIV3.ResponseObject>;
};

export type RouteDocMap = Record<string, OperationDoc>;

export const openApiTags: OpenAPIV3.TagObject[] = [
  { name: "Health", description: "Verificação de saúde e prontidão da API e do banco SQLite." },
  {
    name: "Auth",
    description:
      "Autenticação de sessão via cookie HTTP-only (`sid`) e consulta do usuário autenticado.",
  },
  {
    name: "TeamSpeak",
    description:
      "Conexão do bot de voz, movimentação entre canais e listagem de canais e usuários do TS6.",
  },
  {
    name: "Soundboard",
    description: "Upload, listagem, streaming de prévia, edição e remoção de efeitos sonoros.",
  },
  {
    name: "Commands",
    description: "Gerenciamento e execução manual de comandos personalizados do chat do TeamSpeak.",
  },
  {
    name: "Playback",
    description:
      "Controles de reprodução de áudio (soundboard e música), seek, repetição e volume.",
  },
  {
    name: "Queue",
    description: "Fila unificada de reprodução contendo sons, músicas e vídeos na mesma ordem.",
  },
  {
    name: "Music",
    description:
      "Busca musical, resolução de URLs, importação de playlists, favoritos e histórico de música.",
  },
  {
    name: "Videos",
    description:
      "Biblioteca local de vídeos, upload, thumbnails, pesquisa (local/YouTube) e histórico de vídeos.",
  },
  {
    name: "Video Player",
    description:
      "Transmissão de vídeo (screen sharing WebRTC), controles de player e fila de vídeo.",
  },
  {
    name: "Torrent",
    description:
      "Resolução de Magnet Links e listagem paginada de arquivos de vídeo disponíveis para streaming.",
  },
  {
    name: "History",
    description: "Histórico unificado e paginado de reproduções (sons, músicas e vídeos).",
  },
  {
    name: "Settings",
    description:
      "Configurações gerais do servidor e gerenciamento automático de canais (Auto-Channel).",
  },
  {
    name: "Events",
    description:
      "Gatilhos automáticos que reproduzem sons ao detectar eventos de usuários no TeamSpeak.",
  },
  {
    name: "Realtime",
    description: "Canal WebSocket para recebimento de eventos em tempo real do bot e dos players.",
  },
];

export const sharedSchemas: Record<string, OpenAPIV3.SchemaObject> = {
  ErrorResponse: {
    type: "object",
    required: ["error"],
    properties: {
      error: { type: "string", description: "Mensagem descritiva do erro." },
    },
  },
  OkResponse: {
    type: "object",
    required: ["ok"],
    properties: {
      ok: { type: "boolean", example: true },
    },
  },
  PaginationMeta: {
    type: "object",
    required: ["page", "limit", "total", "totalPages", "hasNextPage", "hasPreviousPage"],
    properties: {
      page: { type: "integer", minimum: 1, example: 1 },
      limit: { type: "integer", minimum: 1, maximum: 100, example: 20 },
      total: { type: "integer", minimum: 0, example: 42 },
      totalPages: { type: "integer", minimum: 0, example: 3 },
      hasNextPage: { type: "boolean", example: true },
      hasPreviousPage: { type: "boolean", example: false },
    },
  },
};

export function jsonResponse(
  description: string,
  example: unknown,
  schema?: OpenAPIV3.SchemaObject | OpenAPIV3.ReferenceObject,
): OpenAPIV3.ResponseObject {
  return {
    description,
    content: {
      "application/json": {
        schema: schema ?? { type: "object", additionalProperties: true },
        example,
      },
    },
  };
}

export function jsonBody(
  description: string,
  schema: OpenAPIV3.SchemaObject,
  example: unknown,
  required = true,
): OpenAPIV3.RequestBodyObject {
  return {
    required,
    description,
    content: {
      "application/json": {
        schema,
        example,
      },
    },
  };
}

export function jsonBodyExamples(
  description: string,
  schema: OpenAPIV3.SchemaObject,
  examples: Record<string, { summary: string; value: unknown }>,
  required = true,
): OpenAPIV3.RequestBodyObject {
  return {
    required,
    description,
    content: {
      "application/json": {
        schema,
        examples,
      },
    },
  };
}

export function multipartFileBody(
  description: string,
  fieldName = "file",
): OpenAPIV3.RequestBodyObject {
  return {
    required: true,
    description,
    content: {
      "multipart/form-data": {
        schema: {
          type: "object",
          required: [fieldName],
          properties: {
            [fieldName]: {
              type: "string",
              format: "binary",
              description: "Arquivo enviado no formulário multipart.",
            },
          },
        },
      },
    },
  };
}

export function errorResponse(
  description: string,
  message: string,
  extraExamples?: Record<string, { summary: string; value: { error: string } }>,
): OpenAPIV3.ResponseObject {
  if (extraExamples) {
    return {
      description,
      content: {
        "application/json": {
          schema: { $ref: "#/components/schemas/ErrorResponse" },
          examples: extraExamples,
        },
      },
    };
  }

  return {
    description,
    content: {
      "application/json": {
        schema: { $ref: "#/components/schemas/ErrorResponse" },
        example: { error: message },
      },
    },
  };
}

export const unauthorizedError = errorResponse(
  "Sessão ausente, inválida ou expirada.",
  "Não autenticado",
);

export const forbiddenAdminError = errorResponse(
  "Usuário autenticado sem permissão de administrador.",
  "Permissão de administrador necessária",
);

export const badRequestError = (message = "Dados inválidos") =>
  errorResponse("Parâmetros ou corpo da requisição inválidos.", message);

export const notFoundError = (message = "Recurso não encontrado") =>
  errorResponse("Recurso não encontrado.", message);

export const conflictError = (message = "Conflito com o estado atual do recurso") =>
  errorResponse("Conflito de estado ou operação já em andamento.", message);

export const unavailableError = (message = "Recurso desativado nas configurações") =>
  errorResponse("Recurso ou provedor desativado/indisponível.", message);

export const idPathParam = (description = "ID numérico do recurso"): OpenAPIV3.ParameterObject => ({
  name: "id",
  in: "path",
  required: true,
  description,
  schema: { type: "integer", minimum: 1 },
  example: 1,
});

export const uuidPathParam = (description = "UUID do recurso"): OpenAPIV3.ParameterObject => ({
  name: "id",
  in: "path",
  required: true,
  description,
  schema: { type: "string", format: "uuid" },
  example: "550e8400-e29b-41d4-a716-446655440000",
});

export const paginationParameters: OpenAPIV3.ParameterObject[] = [
  {
    name: "page",
    in: "query",
    required: false,
    description: "Número da página (inteiro positivo, padrão 1).",
    schema: { type: "integer", minimum: 1, default: 1 },
    example: 1,
  },
  {
    name: "limit",
    in: "query",
    required: false,
    description: "Quantidade de itens por página (entre 1 e 100, padrão 20).",
    schema: { type: "integer", minimum: 1, maximum: 100, default: 20 },
    example: 20,
  },
];

export const okResponse = (description = "Operação concluída com sucesso.") =>
  jsonResponse(description, { ok: true }, { $ref: "#/components/schemas/OkResponse" });
