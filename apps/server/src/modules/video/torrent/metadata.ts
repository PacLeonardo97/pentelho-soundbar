import parseTorrent, { type Instance } from "parse-torrent";

import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";
import type { Torrent } from "./sdk.js";
import { safeTorrentPath, torrentError } from "./security.js";

export function validateTorrentMetadata(data: Instance, hash: string, cacheBytes: number) {
  const files = data.files;
  const pieceLength = data.pieceLength ?? 0;
  if (
    data.infoHash !== hash ||
    !Array.isArray(files) ||
    !files.length ||
    files.length > TORRENT_LIMITS.maxFiles ||
    !data.pieces?.length ||
    data.pieces.length > TORRENT_LIMITS.maxPieces
  )
    throw torrentError("Metadados do torrent inválidos ou grandes demais");
  if (
    !Number.isSafeInteger(pieceLength) ||
    pieceLength < 16384 ||
    pieceLength > Math.min(cacheBytes, TORRENT_LIMITS.maxPieceBytes) ||
    !Number.isSafeInteger(data.length) ||
    data.length! <= 0
  )
    throw torrentError("Tamanho de arquivo ou chunk não suportado");
  if (
    files.some(
      (file) =>
        !Number.isSafeInteger(file.length) ||
        file.length < 0 ||
        !Number.isSafeInteger(file.offset) ||
        file.offset < 0 ||
        !safeTorrentPath(file.path),
    )
  )
    throw torrentError("Arquivo inseguro nos metadados do torrent");

  return data;
}

/** Guard the pinned SDK entry point using its official parser, before File/Piece allocation. */
export function guardMetadata(torrent: Torrent, cacheBytes: number, invalid: () => void) {
  const original = Reflect.get(torrent, "_onMetadata") as (value: Instance) => Promise<void>;
  Reflect.set(torrent, "_onMetadata", async (value: Uint8Array | Instance) => {
    if (torrent.destroyed) return;
    try {
      const parsed = validateTorrentMetadata(
        await parseTorrent(value),
        torrent.infoHash,
        cacheBytes,
      );
      Object.assign(parsed, {
        announce: [...torrent.announce],
        urlList: [],
        peerAddresses: [...(torrent.peerAddresses ?? [])],
      });
      delete parsed.xs;
      delete (parsed as Record<string, unknown>).as;
      delete (parsed as Record<string, unknown>).ws;
      await original.call(torrent, parsed);
    } catch {
      invalid();
      torrent.destroy({ destroyStore: true }, () => {});
    }
  });
}
