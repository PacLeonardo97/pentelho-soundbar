import { dirname, resolve } from "node:path";

import { z } from "zod";

import { TS_QUERY_PROTOCOL } from "./constants/teamspeak.constants.js";
import { storagePath } from "./storage-paths.js";

const port = (fallback: number) => z.coerce.number().int().min(1).max(65535).default(fallback);
const flag = z.enum(["true", "false"]).transform((value) => value === "true");
const schema = z.object({
  NODE_ENV: z.enum(["development", "test", "production"]).default("development"),
  TZ: z
    .string()
    .default("America/Sao_Paulo")
    .refine((value) => {
      try {
        new Intl.DateTimeFormat("en", { timeZone: value });

        return true;
      } catch {
        return false;
      }
    }),
  LOG_LEVEL: z.enum(["fatal", "error", "warn", "info", "debug", "trace", "silent"]).default("info"),
  WEB_PORT: port(8080),
  WEB_BIND_ADDRESS: z.string().min(1).default("127.0.0.1"),
  TS_HOST: z.string().default(""),
  TS_PORT: port(9987),
  TS_PASSWORD: z.string().default(""),
  TS_CHANNEL_PASSWORD: z.string().default(""),
  TS_QUERY_HOST: z.string().default(""),
  TS_QUERY_PORT: port(10022),
  TS_QUERY_SERVER_ID: z.coerce.number().int().positive().default(1),
  TS_QUERY_PROTOCOL: z.enum(["ssh", "raw"]).default(TS_QUERY_PROTOCOL),
  TS_QUERY_USER: z.string().default(""),
  TS_QUERY_PASSWORD: z.string().default(""),
  TS_QUERY_HOST_FINGERPRINT: z.string().default(""),
  DATA_PATH: z.string().min(1).default("./data"),
  ADMIN_USERNAME: z.string().min(1).default("admin"),
  ADMIN_PASSWORD: z.string().default(""),
  JWT_SECRET: z.string().default(""),
  SPOTIFY_CLIENT_ID: z.string().default(""),
  SPOTIFY_CLIENT_SECRET: z.string().default(""),
  WEBRTC_STUN_URL: z
    .string()
    .regex(/^(?:stuns?:[^\s]+)?$/)
    .default(""),
  WEBRTC_TURN_URL: z
    .string()
    .regex(/^(?:turns?:[^\s]+)?$/)
    .default(""),
  WEBRTC_TURN_USERNAME: z.string().default(""),
  WEBRTC_TURN_PASSWORD: z.string().default(""),
  COOKIE_SECURE: flag.default(false),
  VIDEO_POC_API_URL: z.string().url().optional(),
});
export type Environment = z.infer<typeof schema>;
/** No raw values in validation errors: credentials must never reach logs. */
export function parseEnvironment(source: Record<string, string | undefined>): Environment {
  let dataPath = source.DATA_PATH;
  if (!dataPath) {
    const legacy = {
      DATABASE_PATH: "database/soundbot.sqlite",
      SOUNDS_PATH: "sounds",
      IDENTITY_PATH: "identity",
      VIDEOS_PATH: "videos",
      VIDEO_THUMBNAILS_PATH: "video-thumbnails",
    };
    const roots = Object.entries(legacy)
      .filter(([key]) => source[key])
      .map(([key, part]) => {
        const path = storagePath(source[key], part);
        const root = key === "DATABASE_PATH" ? dirname(dirname(path)) : dirname(path);
        if (resolve(root, part) !== path)
          throw new Error(`Caminho legado incompatível com DATA_PATH: ${key}`);

        return root;
      });
    if (new Set(roots).size > 1)
      throw new Error(
        "Caminhos legados divergentes: configure DATA_PATH sem mover os dados existentes",
      );
    dataPath = roots[0];
  }

  const result = schema.safeParse({ ...source, DATA_PATH: dataPath });
  if (!result.success)
    throw new Error(
      `Ambiente inválido: ${result.error.issues.map((issue) => issue.path.join(".")).join(", ")}`,
    );

  const value = result.data;
  if (value.NODE_ENV === "production" && (!value.ADMIN_PASSWORD || !value.JWT_SECRET))
    throw new Error("Defina ADMIN_PASSWORD e JWT_SECRET em produção");

  return {
    ...value,
    TS_QUERY_HOST: value.TS_QUERY_HOST || value.TS_HOST,
    TS_QUERY_PORT:
      source.TS_QUERY_PORT === undefined && value.TS_QUERY_PROTOCOL === "raw"
        ? 10011
        : value.TS_QUERY_PORT,
  };
}

/** Infrastructure adapters may read again when constructing an isolated connection. */
export const readEnvironment = () => parseEnvironment(process.env);
export const environment = readEnvironment();
