import { z } from "zod";

import { validate } from "../../shared/application.js";
import type { ApplicationContext } from "../../shared/application-context.js";
import { PaginationHandler } from "../../shared/pagination-handler.js";

const identifier = z.object({ id: z.string().uuid() });

export function registerQueueRoutes({ app, playback }: ApplicationContext) {
  app.get("/api/queue", async (req) => playback.mediaQueue.list(new PaginationHandler(req.query)));

  app.patch("/api/queue/reorder", async (req) => {
    const { ids } = validate(
      z.object({ ids: z.array(z.string().uuid()).max(1000) }).strict(),
      req.body,
    );
    playback.reorderQueue(ids);

    return { ok: true };
  });

  app.post("/api/queue/shuffle", async () => {
    playback.shuffle();

    return { ok: true };
  });

  app.delete("/api/queue/:id", async (req) => {
    playback.removeFromQueue(validate(identifier, req.params).id);

    return { ok: true };
  });

  app.delete("/api/queue", async () => {
    playback.clearQueue();

    return { ok: true };
  });
}
