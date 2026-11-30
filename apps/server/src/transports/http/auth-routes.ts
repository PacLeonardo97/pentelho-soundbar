import { randomUUID, scryptSync, timingSafeEqual } from "node:crypto";

import type Database from "better-sqlite3";
import type { FastifyInstance } from "fastify";
import { z } from "zod";

import { environment } from "../../config/env.js";
import type { createAuth } from "../../modules/auth/auth-service.js";
import { AuthRepository } from "../../modules/auth/repositories/auth-repository.js";
import { validate } from "../../shared/application.js";
export function registerAuthRoutes(
  app: FastifyInstance,
  { auth, sessions }: ReturnType<typeof createAuth>,
  db: Database.Database,
) {
  const repository = new AuthRepository(db);

  app.post("/api/auth/login", async (req, reply) => {
    const body = validate(z.object({ username: z.string(), password: z.string() }), req.body);
    const user = repository.selectUsers().get(body.username) as
      { id: number; password_hash: string; username: string; role: string } | undefined;
    if (!user)
      throw Object.assign(new Error("Credenciais inválidas"), {
        statusCode: 401,
      });

    const [salt, hash] = user.password_hash.split(":");
    const actual = scryptSync(body.password, salt, 64);
    if (!timingSafeEqual(actual, Buffer.from(hash, "hex")))
      throw Object.assign(new Error("Credenciais inválidas"), {
        statusCode: 401,
      });

    const sid = randomUUID();
    sessions.set(sid, {
      id: user.id,
      role: user.role,
      expires: Date.now() + 86400000,
    });
    reply.setCookie("sid", sid, {
      httpOnly: true,
      sameSite: "strict",
      secure: environment.COOKIE_SECURE,
      path: "/",
    });

    return { username: user.username, role: user.role };
  });
  app.post("/api/auth/logout", async (req, reply) => {
    if (req.cookies.sid) sessions.delete(req.cookies.sid);
    reply.clearCookie("sid", { path: "/" });

    return { ok: true };
  });
  app.get("/api/auth/me", async (req) => {
    const s = auth(req);

    return { id: s.id, role: s.role };
  });
}
