import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";
import type { Torrent } from "./sdk.js";
import { safeTorrentPath, torrentError } from "./security.js";

export type TorrentLogger = {
  info?(bindings: Record<string, unknown>, message: string): void;
  warn(bindings: Record<string, unknown>, message: string): void;
  error(bindings: Record<string, unknown>, message: string): void;
  debug?(bindings: Record<string, unknown>, message: string): void;
};

export const noopTorrentLogger: TorrentLogger = {
  info() {},
  warn() {},
  error() {},
  debug() {},
};

export type MetadataShape = {
  infoHash?: string;
  length?: number;
  pieceLength?: number;
  pieces?: readonly unknown[];
  files?: ReadonlyArray<{ name: string; path: string; length: number; offset: number }>;
};

function validateFileEntry(file: { name: string; path: string; length: number; offset: number }) {
  if (!safeTorrentPath(file.path))
    throw torrentError("Caminho de arquivo inseguro detectado nos metadados do torrent", 422);

  if (
    !Number.isSafeInteger(file.length) ||
    file.length < 0 ||
    !Number.isSafeInteger(file.offset) ||
    file.offset < 0
  )
    throw torrentError("Metadados de arquivo contêm tamanho ou offset inválido", 422);
}

/**
 * Validate torrent metadata structural safety and resource limits.
 * Total torrent/file size is NEVER capped to the RAM cache size so multi-GB videos stream progressively.
 */
export function validateTorrentMetadata<T extends MetadataShape>(
  data: T,
  hash: string,
  cacheBytes: number,
): T {
  if (data.infoHash?.toLowerCase() !== hash.toLowerCase())
    throw torrentError("Info hash dos metadados diverge do Magnet Link", 422);

  const files = data.files;
  if (!Array.isArray(files) || !files.length)
    throw torrentError("Metadados do torrent não contêm arquivos", 422);

  if (files.length > TORRENT_LIMITS.maxFiles)
    throw torrentError(
      `Torrent excede o limite de ${TORRENT_LIMITS.maxFiles} arquivos (${files.length})`,
      422,
    );

  if (!data.pieces?.length)
    throw torrentError("Metadados do torrent não contêm lista de pieces", 422);

  if (data.pieces.length > TORRENT_LIMITS.maxPieces)
    throw torrentError(
      `Torrent excede o limite de ${TORRENT_LIMITS.maxPieces} pieces (${data.pieces.length})`,
      422,
    );

  const pieceLength = data.pieceLength ?? 0;
  const maxAllowedPiece = Math.min(cacheBytes, TORRENT_LIMITS.maxPieceBytes);
  if (!Number.isSafeInteger(pieceLength) || pieceLength < 16384)
    throw torrentError(`Tamanho de piece inválido nos metadados (${pieceLength} bytes)`, 422);

  if (pieceLength > maxAllowedPiece)
    throw torrentError(
      `Tamanho de piece (${pieceLength} bytes) excede o limite suportado (${maxAllowedPiece} bytes)`,
      422,
    );

  if (!Number.isSafeInteger(data.length) || data.length! <= 0)
    throw torrentError("Tamanho total inválido nos metadados do torrent", 422);

  for (const file of files) validateFileEntry(file);

  return data;
}

/**
 * Validate torrent metadata using WebTorrent's public `metadata` event (emitted before `ready`
 * and before any piece download when `deselect: true`), propagating the real error cause.
 */
export function guardMetadata(
  torrent: Torrent,
  expectedHash: string,
  cacheBytes: number,
  onInvalid: (error: Error) => void,
  logger: TorrentLogger = noopTorrentLogger,
) {
  torrent.once("metadata", () => {
    if (torrent.destroyed) return;
    try {
      if (!torrent.metadata) throw torrentError("Metadados binários ausentes no torrent", 422);

      if (torrent.metadata.byteLength > TORRENT_LIMITS.metadataBytes)
        throw torrentError(
          `Tamanho dos metadados (${torrent.metadata.byteLength} bytes) excede o limite de ${TORRENT_LIMITS.metadataBytes} bytes`,
          422,
        );

      validateTorrentMetadata(
        {
          infoHash: torrent.infoHash,
          length: torrent.length,
          pieceLength: torrent.pieceLength,
          pieces: torrent.pieces,
          files: torrent.files,
        },
        expectedHash,
        cacheBytes,
      );
    } catch (error) {
      const failure =
        error instanceof Error ? error : torrentError("Falha ao validar metadados do torrent", 422);
      logger.warn(
        { err: failure, infoHash: expectedHash },
        "torrent metadata rejected during validation",
      );
      torrent.destroy({ destroyStore: true }, () => {});
      onInvalid(failure);
    }
  });
}
