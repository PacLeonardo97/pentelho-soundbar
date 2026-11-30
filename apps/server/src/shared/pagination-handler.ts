import type { PaginatedResponse } from "@soundbot/shared";
import { z } from "zod";

const positiveInteger = z
  .string()
  .regex(/^[1-9]\d*$/)
  .transform(Number)
  .pipe(z.number().int().safe());
const paginationQuery = z.object({
  page: positiveInteger.default(1),
  limit: positiveInteger.pipe(z.number().max(100)).default(20),
});

/** Validates list query parameters and builds the common paginated response. */
export class PaginationHandler {
  readonly page: number;
  readonly limit: number;
  readonly offset: number;

  constructor(query: unknown) {
    const result = paginationQuery.safeParse(query);
    if (!result.success)
      throw Object.assign(
        new Error(
          "Paginação inválida: page deve ser inteiro positivo e limit deve estar entre 1 e 100",
        ),
        { statusCode: 400 },
      );
    this.page = result.data.page;
    this.limit = result.data.limit;
    this.offset = (this.page - 1) * this.limit;
    if (!Number.isSafeInteger(this.offset))
      throw Object.assign(new Error("Página fora do intervalo permitido"), { statusCode: 400 });
  }

  response<T>(data: T[], total: number): PaginatedResponse<T> {
    const totalPages = Math.ceil(total / this.limit);

    return {
      data,
      meta: {
        page: this.page,
        limit: this.limit,
        total,
        totalPages,
        hasNextPage: this.page < totalPages,
        hasPreviousPage: this.page > 1,
      },
    };
  }
}
