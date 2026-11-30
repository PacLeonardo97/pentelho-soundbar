import { randomUUID } from "node:crypto";
import { createReadStream, createWriteStream, existsSync, renameSync, unlinkSync } from "node:fs";
import { join } from "node:path";
import { pipeline } from "node:stream/promises";

import type { Command, Sound } from "@soundbot/shared";

import { inspectAudio } from "../../audio-file.js";
import { commandFromName } from "../../chat-commands.js";
import { assertScopedPath } from "../../infrastructure/scoped-files.js";
import { SoundboardRepository } from "../../modules/soundboard/repositories/soundboard-repository.js";
import { commandInput, id, soundInput, trigger, validate } from "../../shared/application.js";
import type { ApplicationContext } from "../../shared/application-context.js";
export function registerSoundboardRoutes({ app, db, env, broadcast }: ApplicationContext) {
  const repository = new SoundboardRepository(db);

  app.get("/api/sounds", async () => repository.selectSounds().all());
  app.get("/api/sounds/:id", async (req) => {
    const p = validate(id, req.params);
    const row = repository.selectSounds2().get(p.id);
    if (!row) throw Object.assign(new Error("Som não encontrado"), { statusCode: 404 });

    return row;
  });
  app.post("/api/sounds", async (req) => {
    const file = await req.file();
    if (!file) throw Object.assign(new Error("Arquivo obrigatório"), { statusCode: 400 });

    const originalName = file.filename
      .split("")
      .filter((char) => char.charCodeAt(0) > 31 && char !== "/" && char !== "\\")
      .join("")
      .slice(0, 100);
    if (!originalName)
      throw Object.assign(new Error("Nome de arquivo inválido"), { statusCode: 400 });

    const id = randomUUID();
    const temporary = join(env.sounds, `${id}.upload`);
    let finalPath: string | undefined;
    try {
      assertScopedPath(env.sounds, temporary);
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- UUID upload path or stored sound path checked with assertScopedPath before access.
      await pipeline(file.file, createWriteStream(temporary, { flags: "wx" }));
      if (file.file.truncated)
        throw Object.assign(new Error("Arquivo excede o limite de upload"), { statusCode: 413 });

      const audio = await inspectAudio(temporary, env.maxDuration);
      const stored = `${id}.${audio.extension}`;
      finalPath = join(env.sounds, stored);
      assertScopedPath(env.sounds, finalPath);
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- UUID upload path or stored sound path checked with assertScopedPath before access.
      renameSync(temporary, finalPath);

      const size = (await import("node:fs")).statSync(finalPath).size;
      const result = repository
        .insertSounds()
        .run(
          originalName.replace(/\.[^.]+$/, ""),
          originalName,
          stored,
          stored,
          audio.mimeType,
          size,
          audio.durationMs,
          50,
        );
      const row = repository.selectSounds2().get(result.lastInsertRowid);
      broadcast("sound.created", row);

      return row;
    } catch (error) {
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- UUID upload path or stored sound path checked with assertScopedPath before access.
      if (existsSync(temporary)) unlinkSync(temporary);
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- UUID upload path or stored sound path checked with assertScopedPath before access.
      if (finalPath && existsSync(finalPath)) unlinkSync(finalPath);
      throw error;
    }
  });
  app.patch("/api/sounds/:id", async (req) => {
    const p = validate(id, req.params),
      b = validate(soundInput, req.body);
    repository.updateSounds().run(b.name ?? null, b.volume ?? null, p.id);

    const row = repository.selectSounds2().get(p.id);
    broadcast("sound.updated", row);

    return row;
  });
  app.delete("/api/sounds/:id", async (req) => {
    const p = validate(id, req.params);
    const row = repository.selectSounds2().get(p.id) as Sound | undefined;
    if (!row) throw Object.assign(new Error("Som não encontrado"), { statusCode: 404 });

    const dependencies = {
      commands: repository.selectCommands().get(p.id),
      events: repository.selectEventTriggers().get(p.id),
    } as { commands: { n: number }; events: { n: number } };
    if (dependencies.commands.n || dependencies.events.n)
      throw Object.assign(
        new Error(
          `Som possui ${dependencies.commands.n} comandos e ${dependencies.events.n} eventos associados`,
        ),
        { statusCode: 409 },
      );
    repository.deleteSounds().run(p.id);
    assertScopedPath(env.sounds, join(env.sounds, row.file_path));
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- UUID upload path or stored sound path checked with assertScopedPath before access.
    unlinkSync(join(env.sounds, row.file_path));
    broadcast("sound.deleted", { id: p.id });

    return { ok: true };
  });
  app.get("/api/sounds/:id/stream", async (req, reply) => {
    const p = validate(id, req.params);
    const row = repository.selectSounds3().get(p.id) as Sound | undefined;
    if (!row) throw Object.assign(new Error("Som não encontrado"), { statusCode: 404 });
    reply.type(row.mime_type);

    assertScopedPath(env.sounds, join(env.sounds, row.file_path));

    // eslint-disable-next-line security/detect-non-literal-fs-filename -- UUID upload path or stored sound path checked with assertScopedPath before access.
    return reply.send(createReadStream(join(env.sounds, row.file_path)));
  });
  app.get("/api/commands", async () => repository.selectCommands2().all());
  app.get("/api/commands/:id", async (req) => {
    const p = validate(id, req.params);

    return repository.selectCommands3().get(p.id) || null;
  });
  app.post("/api/commands", async (req) => {
    const b = validate(commandInput, req.body),
      t = trigger(b.trigger ?? commandFromName(b.name));
    const r = repository
      .insertCommands()
      .run(
        b.name,
        b.description,
        t,
        b.sound_id,
        Number(b.enabled),
        b.cooldown_seconds,
        b.permission,
      );
    const row = repository.selectCommands3().get(r.lastInsertRowid);
    broadcast("command.created", row);

    return row;
  });
  app.patch("/api/commands/:id", async (req) => {
    const p = validate(id, req.params),
      b = validate(commandInput.partial(), req.body);
    if (b.trigger) b.trigger = trigger(b.trigger);

    const old = repository.selectCommands3().get(p.id) as
      (Command & { permission: string }) | undefined;
    if (!old)
      throw Object.assign(new Error("Comando não encontrado"), {
        statusCode: 404,
      });

    const next = {
      ...old,
      ...b,
      enabled: b.enabled === undefined ? old.enabled : Number(b.enabled),
    };
    repository
      .updateCommands()
      .run(
        next.name,
        next.description,
        next.trigger,
        next.sound_id,
        next.enabled,
        next.cooldown_seconds,
        next.permission,
        p.id,
      );

    const row = repository.selectCommands3().get(p.id);
    broadcast("command.updated", row);

    return row;
  });
  app.delete("/api/commands/:id", async (req) => {
    const p = validate(id, req.params);
    repository.deleteCommands().run(p.id);
    broadcast("command.deleted", { id: p.id });

    return { ok: true };
  });
}
