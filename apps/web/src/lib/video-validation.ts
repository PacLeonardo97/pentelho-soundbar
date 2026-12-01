import type { VideoList } from "../types/video";

export function paginateVideos<T>(items: T[], query: URLSearchParams): VideoList<T> {
  const page = Number(query.get("page") ?? 1);
  const limit = Number(query.get("limit") ?? 20);
  const offset = (page - 1) * limit;
  if (
    query.getAll("page").length > 1 ||
    query.getAll("limit").length > 1 ||
    !Number.isSafeInteger(page) ||
    page < 1 ||
    !Number.isSafeInteger(limit) ||
    limit < 1 ||
    limit > 100 ||
    !Number.isSafeInteger(offset) ||
    !Number.isSafeInteger(offset + limit)
  )
    throw new Error("Paginação inválida (HTTP 400)");

  const total = items.length;
  const totalPages = Math.ceil(total / limit);

  return {
    data: items.slice(offset, offset + limit),
    meta: {
      page,
      limit,
      total,
      totalPages,
      hasNextPage: page < totalPages,
      hasPreviousPage: page > 1,
    },
  };
}

export function isYouTubeUrl(value: string) {
  try {
    const url = new URL(value);

    return (
      (url.protocol === "https:" || url.protocol === "http:") &&
      !url.username &&
      !url.password &&
      ["youtube.com", "www.youtube.com", "m.youtube.com", "youtu.be"].includes(url.hostname) &&
      (url.hostname === "youtu.be"
        ? url.pathname.length > 1
        : (url.pathname === "/watch" && Boolean(url.searchParams.get("v"))) ||
          /^\/(shorts|live)\/[^/]+/.test(url.pathname))
    );
  } catch {
    return false;
  }
}

export function validateVideoUpload(file: Pick<File, "name" | "size">) {
  if (!/\.(mp4|mkv|webm|mov|avi)$/i.test(file.name))
    throw new Error("Formato inválido. Envie MP4, MKV, WebM, MOV ou AVI.");
  if (file.size === 0) throw new Error("O arquivo está vazio.");
  if (file.size > 2048 * 1024 * 1024) throw new Error("O vídeo excede o limite de 2048 MB.");
}

const btihPattern = /^urn:btih:([a-f0-9]{40}|[a-z2-7]{32})$/i;

/**
 * Validate a conventional BitTorrent v1 Magnet Link on the client without rejecting
 * optional or unknown protocol parameters (sanitization happens on the backend).
 */
export function parseMagnetLink(input: string): { infoHash: string; name?: string } | null {
  const trimmed = input.trim();
  if (!trimmed || trimmed.length > 8192) return null;

  let url: URL;
  try {
    url = new URL(trimmed);
  } catch {
    return null;
  }

  if (url.protocol !== "magnet:" || url.host || url.pathname) return null;

  const btihValues = url.searchParams.getAll("xt").filter((value) => /^urn:btih:/i.test(value));
  if (!btihValues.length) return null;

  const hashes = new Set<string>();

  for (const xt of btihValues) {
    const match = btihPattern.exec(xt);
    if (!match) return null;
    hashes.add(match[1]!.toLowerCase());
  }

  if (hashes.size !== 1) return null;

  const rawName = url.searchParams.get("dn")?.trim();

  return {
    infoHash: [...hashes][0]!,
    ...(rawName ? { name: rawName.slice(0, 200) } : {}),
  };
}

export function isValidMagnetLink(input: string) {
  return parseMagnetLink(input) !== null;
}
