import { randomUUID } from "node:crypto";

import type { VideoItem } from "@soundbot/shared";
import type Database from "better-sqlite3";

export type TorrentSource = {
  id: string;
  info_hash: string;
  file_index: number;
  magnet: string;
  file_path: string;
  file_size: number;
  title: string;
  description: string;
  created_at: string;
};
export class TorrentSourceRepository {
  constructor(private readonly db: Database.Database) {}
  get(id: string) {
    return this.db.prepare("SELECT * FROM torrent_sources WHERE id=?").get(id) as
      TorrentSource | undefined;
  }
  findByInfoHash(infoHash: string) {
    return this.db
      .prepare(
        "SELECT * FROM torrent_sources WHERE info_hash=? AND file_index >= 0 AND file_path != '' ORDER BY created_at DESC LIMIT 1",
      )
      .get(infoHash) as TorrentSource | undefined;
  }
  save(input: Omit<TorrentSource, "id" | "created_at">) {
    const id = randomUUID();
    this.db
      .prepare(
        "INSERT INTO torrent_sources(id,info_hash,file_index,magnet,file_path,file_size,title,description) VALUES (@id,@info_hash,@file_index,@magnet,@file_path,@file_size,@title,@description)",
      )
      .run({ id, ...input });

    return this.get(id)!;
  }
  updateResolvedFile(
    id: string,
    input: { file_index: number; file_path: string; file_size: number; title?: string },
  ) {
    const existing = this.get(id);
    if (!existing) return undefined;

    const nextTitle =
      input.title && (!existing.title || existing.title === existing.info_hash)
        ? input.title
        : existing.title;
    this.db
      .prepare(
        "UPDATE torrent_sources SET file_index=@file_index, file_path=@file_path, file_size=@file_size, title=@title WHERE id=@id",
      )
      .run({
        id,
        file_index: input.file_index,
        file_path: input.file_path,
        file_size: input.file_size,
        title: nextTitle,
      });

    return this.get(id);
  }
}
export function torrentVideo(row: TorrentSource): VideoItem {
  return {
    id: row.id,
    provider: "torrent",
    title: row.title,
    description: row.description,
    thumbnailUrl: "",
    duration: 0,
    width: 0,
    height: 0,
    fps: 0,
    sizeBytes: row.file_size,
    createdAt: row.created_at,
    torrent: {
      infoHash: row.info_hash,
      fileIndex: row.file_index,
      fileName: row.file_path,
      metadataResolved: row.file_index >= 0 && Boolean(row.file_path),
    },
  };
}
