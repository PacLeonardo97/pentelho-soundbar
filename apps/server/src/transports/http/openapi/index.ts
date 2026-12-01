import type { FastifyDynamicSwaggerOptions } from "@fastify/swagger";
import type { FastifySwaggerUiOptions } from "@fastify/swagger-ui";
import type { OpenAPIV3 } from "openapi-types";

import { audioDocs } from "./audio-docs.js";
import { coreDocs } from "./core-docs.js";
import { openApiTags, type RouteDocMap, sharedSchemas } from "./helpers.js";
import { videoDocs } from "./video-docs.js";

export const routeDocs: RouteDocMap = {
  ...coreDocs,
  ...audioDocs,
  ...videoDocs,
};

const HTTP_METHODS = ["get", "post", "put", "patch", "delete"] as const;

function enrichOperation(
  operation: OpenAPIV3.OperationObject,
  key: string,
): OpenAPIV3.OperationObject {
  const doc = routeDocs[key];
  if (!doc) return operation;

  return {
    ...operation,
    tags: doc.tags,
    summary: doc.summary,
    description: doc.description,
    security: doc.public ? [] : [{ cookieAuth: [] }],
    ...(doc.parameters ? { parameters: doc.parameters } : {}),
    ...(doc.requestBody ? { requestBody: doc.requestBody } : {}),
    responses: doc.responses,
  };
}

export const swaggerOptions: FastifyDynamicSwaggerOptions = {
  exposeHeadRoutes: false,
  openapi: {
    openapi: "3.0.3",
    info: {
      title: "SoundBot — TeamSpeak 6 Soundbot API",
      version: "0.1.0",
      description:
        "API REST e WebSocket do SoundBot para TeamSpeak 6: Soundboard, comandos de chat, Music Player, transmissão de vídeo (local, YouTube e Torrent via WebRTC), fila unificada, histórico e configurações.\n\n**Autenticação:** faça login em `POST /api/auth/login` para receber o cookie HTTP-only `sid`. Todas as rotas `/api/*` (exceto `/api/health`, `/api/ready` e `/api/auth/login`) exigem sessão autenticada.",
    },
    tags: openApiTags,
    components: {
      securitySchemes: {
        cookieAuth: {
          type: "apiKey",
          in: "cookie",
          name: "sid",
          description: "Cookie HTTP-only de sessão criado por `POST /api/auth/login`.",
        },
      },
      schemas: sharedSchemas,
    },
  },
  transformObject(documentObject) {
    if (!("openapiObject" in documentObject)) return documentObject.swaggerObject;

    const doc = documentObject.openapiObject as OpenAPIV3.Document;
    if (!doc.paths) return doc;

    for (const [path, pathItem] of Object.entries(doc.paths)) {
      if (!pathItem) continue;

      for (const method of HTTP_METHODS) {
        const operation = pathItem[method];
        if (!operation) continue;
        pathItem[method] = enrichOperation(operation, `${method.toUpperCase()} ${path}`);
      }
    }

    if (!doc.paths["/ws"] && routeDocs["GET /ws"]) {
      doc.paths["/ws"] = {
        get: enrichOperation({ responses: {} }, "GET /ws"),
      };
    }

    return doc;
  },
};

export const swaggerUiOptions: FastifySwaggerUiOptions = {
  routePrefix: "/docs",
  uiConfig: {
    docExpansion: "list",
    deepLinking: true,
    displayRequestDuration: true,
    filter: true,
    persistAuthorization: true,
    defaultModelsExpandDepth: 1,
  },
};
