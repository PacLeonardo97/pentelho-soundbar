import { randomUUID, scryptSync, timingSafeEqual } from "node:crypto";

import type Database from "better-sqlite3";
import type { FastifyRequest } from "fastify";

import { environment } from "../../config/env.js";

export function createAuth(db: Database.Database) {
  const secret = environment.JWT_SECRET;
  const admin = environment.ADMIN_USERNAME;
  const password = environment.ADMIN_PASSWORD;
  if (environment.NODE_ENV === "production" && (!secret || !password))
    throw new Error("Defina ADMIN_PASSWORD e JWT_SECRET");
  if (password) {
    const existing = db
      .prepare("SELECT id,password_hash FROM users WHERE username=?")
      .get(admin) as { id: number; password_hash: string } | undefined;
    const [currentSalt, currentHash] = existing?.password_hash.split(":") ?? [];
    const currentPasswordMatches = Boolean(
      currentSalt &&
      currentHash &&
      /^[a-f0-9]{128}$/i.test(currentHash) &&
      timingSafeEqual(scryptSync(password, currentSalt, 64), Buffer.from(currentHash, "hex")),
    );
    if (!currentPasswordMatches) {
      const salt = randomUUID();
      const hash = `${salt}:${scryptSync(password, salt, 64).toString("hex")}`;
      if (existing) {
        db.prepare("UPDATE users SET password_hash=?,updated_at=CURRENT_TIMESTAMP WHERE id=?").run(
          hash,
          existing.id,
        );
      } else {
        db.prepare("INSERT INTO users(username,password_hash,role) VALUES (?,?,?)").run(
          admin,
          hash,
          "admin",
        );
      }
    }
  }

  const sessions = new Map<string, { id: number; role: string; expires: number }>();
  const tokens = new Set<string>();
  function auth(req: FastifyRequest) {
    const sid = req.cookies?.sid;
    const session = sid && sessions.get(sid);
    if (session && session.expires > Date.now()) return session;

    const bearer = req.headers.authorization?.match(/^Bearer (.+)$/)?.[1];
    if (bearer && tokens.has(bearer)) return { id: 0, role: "admin", expires: Infinity };
    throw Object.assign(new Error("Não autenticado"), { statusCode: 401 });
  }

  return { auth, sessions };
}
