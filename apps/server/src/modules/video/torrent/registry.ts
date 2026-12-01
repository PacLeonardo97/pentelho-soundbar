import { randomUUID } from "node:crypto";
import { lstat, mkdir, readdir, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";

export class TorrentRegistry {
  constructor(private readonly root = TORRENT_LIMITS.root) {}
  private async directory(path: string) {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Backend-owned temp directory, never derived from torrent names or request paths.
    await mkdir(path, { recursive: true, mode: 0o700 });

    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Inspect ownership and reject symlinks before touching our private temp directory.
    const stat = await lstat(path);
    if (
      !stat.isDirectory() ||
      stat.isSymbolicLink() ||
      (process.getuid && stat.uid !== process.getuid())
    )
      throw new Error("Diretório temporário de torrent inseguro");
  }
  async cleanup() {
    await this.directory(dirname(this.root));
    await this.directory(this.root);

    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Private, ownership-checked backend temp root.
    const entries = await readdir(this.root);

    for (const name of entries) {
      if (!/^session-[a-f0-9-]{36}$/.test(name)) continue;

      const path = join(this.root, name);
      try {
        // eslint-disable-next-line security/detect-non-literal-fs-filename -- Strict generated session basename below the checked private temp root.
        const stat = await lstat(path);
        if (stat.isSymbolicLink() || !stat.isDirectory()) continue;

        // eslint-disable-next-line security/detect-non-literal-fs-filename -- Read only our fixed marker; torrent names are never filesystem paths.
        const marker = JSON.parse(await readFile(join(path, "owner.json"), "utf8")) as {
          owner?: string;
          pid?: number;
        };
        if (
          marker.owner !== "soundbot-torrent-v1" ||
          !Number.isSafeInteger(marker.pid) ||
          marker.pid! < 1
        )
          continue;
        try {
          process.kill(marker.pid!, 0);
          continue;
        } catch (error) {
          if ((error as NodeJS.ErrnoException).code !== "ESRCH") continue;
        }

        await rm(path, { recursive: true, force: true });
      } catch {
        /* Unrecognized or incomplete markers are never treated as owned files. */
      }
    }
  }
  async create() {
    await this.cleanup();

    const path = join(this.root, `session-${randomUUID()}`);
    await this.directory(path);

    const marker = JSON.stringify({ owner: "soundbot-torrent-v1", pid: process.pid });
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed ownership marker in a generated private session directory.
    await writeFile(join(path, "owner.json"), marker, { flag: "wx", mode: 0o600 });

    return {
      bytes: Buffer.byteLength(marker),
      close: async () => {
        await rm(path, { recursive: true, force: true });
      },
    };
  }
}
