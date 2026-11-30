import type { Command } from "@soundbot/shared";

import { ApplicationRepository } from "../modules/soundboard/repositories/application-repository.js";

const repository = new ApplicationRepository(db);
import { randomUUID } from "node:crypto";

import { z } from "zod";

import { reservedCommands } from "../chat-commands.js";
import { db, playback } from "../core.js";
import { type MusicTrack } from "../music.js";

export function validate<T extends z.ZodTypeAny>(schema: T, value: unknown): z.infer<T> {
  const result = schema.safeParse(value);
  if (!result.success) throw Object.assign(new Error(result.error.message), { statusCode: 400 });

  return result.data;
}

export const id = z.object({ id: z.coerce.number().int().positive() });
export function trigger(v: string) {
  const t = v.trim().toLowerCase().replace(/^!+/, "");
  if (!/^[a-z0-9_-]{2,32}$/.test(t) || reservedCommands.has(t))
    throw Object.assign(new Error("Comando inválido ou reservado"), {
      statusCode: 400,
    });

  return t;
}

export const soundInput = z.object({
  name: z.string().trim().min(1).max(100).optional(),
  volume: z.number().int().min(0).max(100).optional(),
});
export const commandInput = z.object({
  name: z.string().trim().min(1).max(100),
  description: z.string().max(500).default(""),
  trigger: z.string().optional(),
  sound_id: z.number().int().positive(),
  enabled: z.boolean().default(true),
  cooldown_seconds: z.number().int().min(0).max(86400).default(0),
  permission: z.enum(["everyone", "admin"]).default("everyone"),
});

const cooldown = new Map<string, number>();
export function execute(
  command: (Command & { permission: string }) | undefined,
  uid: string,
  source: "teamspeak" | "web" | "api",
  requestedName?: string,
) {
  if (!command || !command.enabled)
    throw Object.assign(new Error("Comando indisponível"), { statusCode: 404 });
  if (command.permission === "admin" && source === "teamspeak")
    throw Object.assign(new Error("Sem permissão"), { statusCode: 403 });

  const key = `${command.id}:${uid}`;
  const now = Date.now();
  const until = cooldown.get(key) || 0;
  if (now < until)
    throw Object.assign(new Error(`Aguarde ${Math.ceil((until - now) / 1000)}s`), {
      statusCode: 429,
    });
  cooldown.set(key, now + command.cooldown_seconds * 1000);

  return playback.enqueue({
    id: randomUUID(),
    soundId: command.sound_id,
    commandId: command.id,
    requestedBy: uid,
    requestedName: requestedName ?? (source === "web" ? "admin" : uid),
    source,
  });
}

export function saveMusicTrack(track: MusicTrack) {
  repository
    .insertMusicTracks()
    .run(
      track.provider,
      track.providerId,
      track.title,
      track.artist,
      track.album,
      track.durationMs,
      track.thumbnail,
      track.url,
      Number(track.playable),
    );

  return repository.selectMusicTracks().get(track.provider, track.providerId) as MusicTrack & {
    id: number;
  };
}
