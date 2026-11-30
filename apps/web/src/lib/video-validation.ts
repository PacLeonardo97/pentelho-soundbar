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
