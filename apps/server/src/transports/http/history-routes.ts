import { z } from "zod";

import { HistoryRepository } from "../../modules/history/history-repository.js";
import { validate } from "../../shared/application.js";
import type { ApplicationContext } from "../../shared/application-context.js";
import { PaginationHandler } from "../../shared/pagination-handler.js";

export function registerHistoryRoutes({ app, db }: ApplicationContext) {
  const history = new HistoryRepository(db);
  app.get("/api/history", async (req) => {
    const { kind } = validate(
      z.object({
        kind: z
          .string()
          .regex(/^[a-z][a-z0-9_-]{0,49}$/)
          .optional(),
      }),
      req.query,
    );

    return history.paginate(new PaginationHandler(req.query), kind);
  });
}
