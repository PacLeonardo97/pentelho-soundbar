import { randomUUID } from "node:crypto";
import { createReadStream, createWriteStream } from "node:fs";
import { mkdir, rename, stat, statfs, unlink } from "node:fs/promises";
import { extname, join } from "node:path";
import { type Readable, Transform } from "node:stream";
import { pipeline } from "node:stream/promises";

import { videoConfig as config } from "../../../config/video.js";
import { assertScopedPath } from "../../../infrastructure/scoped-files.js";
import { type LocalVideoProvider } from "../providers/local-video-provider.js";
import { publicVideo, type VideoRepository } from "../repositories/video-repository.js";

export class VideoLibraryService {
  private uploading = false;
  constructor(
    private readonly repository: VideoRepository,
    private readonly provider: LocalVideoProvider,
    private readonly notify: (type: string, payload: unknown) => void,
  ) {}
  async initialize() {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Operator-owned storage root; generated UUID filenames, scoped validation before external reads.
    await mkdir(config.VIDEOS_PATH, { recursive: true });
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Operator-owned storage root; generated UUID filenames, scoped validation before external reads.
    await mkdir(config.VIDEO_THUMBNAILS_PATH, { recursive: true });
  }
  get(id: string) {
    const row = this.repository.get(id);
    if (!row) throw Object.assign(new Error("Vídeo não encontrado"), { statusCode: 404 });

    return row;
  }
  async space(bytes: number) {
    const disk = await statfs(config.VIDEOS_PATH);
    if (disk.bavail * disk.bsize < bytes + 64 * 1024 * 1024)
      throw Object.assign(new Error("Espaço em disco insuficiente"), { statusCode: 507 });
  }
  async upload(file: {
    filename: string;
    mimetype: string;
    file: Readable & { truncated?: boolean };
  }) {
    if (this.uploading)
      throw Object.assign(new Error("Outro upload de vídeo está em andamento"), {
        statusCode: 409,
      });
    this.uploading = true;

    const id = randomUUID(),
      extension = extname(file.filename).slice(1).toLowerCase();
    const stored = `${id}.${extension}`,
      temporary = join(config.VIDEOS_PATH, `${id}.upload`),
      target = join(config.VIDEOS_PATH, stored),
      thumbnail = join(config.VIDEO_THUMBNAILS_PATH, `${id}.jpg`);
    try {
      const used = this.repository.size(),
        quota = config.VIDEO_MAX_STORAGE_SIZE_GB * 1024 ** 3;
      let received = 0,
        lastCheck = 0;
      await this.space(config.VIDEO_MAX_UPLOAD_SIZE_MB * 1024 ** 2);

      const guard = new Transform({
        transform: (chunk: Buffer, _encoding, callback) => {
          received += chunk.length;
          if (received > config.VIDEO_MAX_UPLOAD_SIZE_MB * 1024 ** 2 || received + used > quota) {
            callback(
              Object.assign(new Error("Limite de armazenamento ou upload excedido"), {
                statusCode: 413,
              }),
            );

            return;
          }

          if (received - lastCheck >= 8 * 1024 ** 2) {
            lastCheck = received;
            void this.space(chunk.length).then(
              () => callback(null, chunk),
              (error) => callback(error as Error),
            );
          } else callback(null, chunk);
        },
      });
      assertScopedPath(config.VIDEOS_PATH, temporary);
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Operator-owned storage root; generated UUID filenames, scoped validation before external reads.
      await pipeline(file.file, guard, createWriteStream(temporary, { flags: "wx" }));
      if (file.file.truncated)
        throw Object.assign(new Error("Upload excede limite"), { statusCode: 413 });

      const metadata = await this.provider.inspect(temporary, extension, file.mimetype);
      await this.provider.thumbnail(temporary, thumbnail);
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Operator-owned storage root; generated UUID filenames, scoped validation before external reads.
      await rename(temporary, target);

      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Operator-owned storage root; generated UUID filenames, scoped validation before external reads.
      const size = (await stat(target)).size;
      const row = this.repository.add({
        id,
        title: file.filename.replace(/\.[^.]+$/, "").slice(0, 200),
        description: "",
        stored_filename: stored,
        size_bytes: size,
        ...metadata,
      });
      const result = publicVideo(row);
      this.notify("video:library:updated", { id });

      return result;
    } catch (error) {
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Operator-owned storage root; generated UUID filenames, scoped validation before external reads.
      await Promise.all([temporary, target, thumbnail].map((path) => unlink(path).catch(() => {})));
      throw error;
    } finally {
      this.uploading = false;
    }
  }
  update(id: string, input: { title?: string; description?: string }) {
    const old = this.get(id);
    const row = this.repository.update(
      id,
      input.title ?? old.title,
      input.description ?? old.description,
    );
    this.notify("video:library:updated", { id });

    return publicVideo(row);
  }
  async delete(id: string) {
    const row = this.get(id);
    const path = join(config.VIDEOS_PATH, row.stored_filename),
      thumbnail = join(config.VIDEO_THUMBNAILS_PATH, `${id}.jpg`);
    assertScopedPath(config.VIDEOS_PATH, path);
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Operator-owned storage root; generated UUID filenames, scoped validation before external reads.
    await unlink(path).catch((error) => {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    });
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Operator-owned storage root; generated UUID filenames, scoped validation before external reads.
    await unlink(thumbnail).catch(() => {});
    this.repository.delete(id);
    this.notify("video:library:updated", { id });

    return { ok: true };
  }
  thumbnail(id: string) {
    this.get(id);

    const path = join(config.VIDEO_THUMBNAILS_PATH, `${id}.jpg`);
    assertScopedPath(config.VIDEO_THUMBNAILS_PATH, path);

    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Operator-owned storage root; generated UUID filenames, scoped validation before external reads.
    return createReadStream(path);
  }
}
