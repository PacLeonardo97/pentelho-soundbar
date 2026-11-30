import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import Database from "better-sqlite3";

import { HistoryRepository } from "../src/modules/music/repositories/history-repository.js";
import { PaginationHandler } from "../src/shared/pagination-handler.js";

void test("paginação valida limites, padrões e parâmetros inválidos", () => {
  const pagination = new PaginationHandler({});
  assert.deepEqual(pagination.response([], 0), {
    data: [],
    meta: {
      page: 1,
      limit: 20,
      total: 0,
      totalPages: 0,
      hasNextPage: false,
      hasPreviousPage: false,
    },
  });

  for (const query of [
    { page: "0" },
    { page: "-1" },
    { page: "1.5" },
    { limit: "101" },
    { limit: "0" },
    { page: ["1"] },
    { page: "" },
    { page: "9007199254740991", limit: "100" },
  ])
    assert.throws(() => new PaginationHandler(query), { statusCode: 400 });
});

void test("histórico pagina no SQLite, conta além de 200 registros e mantém ordenação estável", () => {
  const db = new Database(":memory:");
  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed migration URL from the repository, no external input.
    db.exec(readFileSync(new URL("../migrations/001_initial.sql", import.meta.url), "utf8"));
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed migration URL from the repository, no external input.
    db.exec(readFileSync(new URL("../migrations/002_music.sql", import.meta.url), "utf8"));
    db.exec(
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed migration URL from the repository, no external input.
      readFileSync(
        new URL("../migrations/003_music_history_requests.sql", import.meta.url),
        "utf8",
      ),
    );

    for (const name of ["004_video_library.sql", "005_video_collections.sql", "006_history.sql"]) {
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Names come exclusively from this fixed migration fixture list.
      db.exec(readFileSync(new URL(`../migrations/${name}`, import.meta.url), "utf8"));
    }

    const repository = new HistoryRepository(db);
    assert.equal(repository.paginate(new PaginationHandler({})).meta.total, 0);

    const insert = db.prepare(
      "INSERT INTO playback_history(requested_by,source,status,played_at) VALUES ('test','web','completed','2026-01-01 00:00:00')",
    );

    for (let i = 0; i < 205; i++) insert.run();

    const first = repository.paginate(new PaginationHandler({ page: "1", limit: "100" }));
    const second = repository.paginate(new PaginationHandler({ page: "2", limit: "100" }));
    const last = repository.paginate(new PaginationHandler({ page: "3", limit: "100" }));
    assert.equal(first.data.length, 100);
    assert.equal(second.data.length, 100);
    assert.equal(last.data.length, 5);
    assert.equal(first.meta.total, 205);
    assert.equal(first.meta.totalPages, 3);
    assert.equal(last.meta.hasNextPage, false);
    assert.equal(last.meta.hasPreviousPage, true);

    const ids = [...first.data, ...second.data, ...last.data].map(
      (row) => (row as { id: number }).id,
    );
    assert.equal(new Set(ids).size, 205);
    assert.equal(ids[0], 205);
    assert.equal(ids[204], 1);

    const outside = repository.paginate(new PaginationHandler({ page: "4", limit: "100" }));
    assert.deepEqual(outside.data, []);
    assert.equal(outside.meta.total, 205);
  } finally {
    db.close();
  }
});
