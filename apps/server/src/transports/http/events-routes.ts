import { z } from "zod";

import { EventsRepository } from "../../modules/events/repositories/events-repository.js";
import { id, validate } from "../../shared/application.js";
import type { ApplicationContext } from "../../shared/application-context.js";
export function registerEventsRoutes({ app, db }: ApplicationContext) {
  const repository = new EventsRepository(db);

  app.get("/api/events", async () => repository.selectEventTriggers().all());

  const eventInput = z.object({
    event_type: z.enum(["user.joined", "user.left", "user.moved"]),
    target_uid: z.string().optional(),
    channel_id: z.string().optional(),
    sound_id: z.number().int().positive(),
    enabled: z.boolean().default(true),
  });
  app.post("/api/events", async (req) => {
    const b = validate(eventInput, req.body);
    const r = repository
      .insertEventTriggers()
      .run(b.event_type, b.target_uid || null, b.channel_id || null, b.sound_id, Number(b.enabled));

    return repository.selectEventTriggers2().get(r.lastInsertRowid);
  });
  app.patch("/api/events/:id", async (req) => {
    const p = validate(id, req.params),
      b = validate(eventInput.partial(), req.body),
      old = repository.selectEventTriggers2().get(p.id) as
        | {
            event_type: string;
            target_uid: string | null;
            channel_id: string | null;
            sound_id: number;
            enabled: number;
          }
        | undefined;
    if (!old)
      throw Object.assign(new Error("Evento não encontrado"), {
        statusCode: 404,
      });

    const n = { ...old, ...b };
    repository
      .updateEventTriggers()
      .run(
        n.event_type,
        n.target_uid || null,
        n.channel_id || null,
        n.sound_id,
        Number(n.enabled),
        p.id,
      );

    return repository.selectEventTriggers2().get(p.id);
  });
  app.delete("/api/events/:id", async (req) => {
    const p = validate(id, req.params);
    repository.deleteEventTriggers().run(p.id);

    return { ok: true };
  });
}
