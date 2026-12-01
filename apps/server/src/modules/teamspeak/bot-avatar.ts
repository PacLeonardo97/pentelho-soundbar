import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { Readable } from "node:stream";

import type { Client } from "@echosixhiya/teamspeak-client";
import { ServerExtension } from "@honeybbq/teamspeak";
import { uploadAvatar, uploadS3Avatar } from "@honeybbq/teamspeak/client";

import { HoneyVoiceClient } from "./honey-voice-client.js";

export const BOT_AVATAR_URL = new URL("../../../assets/bot-avatar.png", import.meta.url);

export interface BotAvatarResult {
  readonly mode: "s3" | "classic" | "legacy";
  readonly md5: string;
  readonly bytes: number;
  readonly serverVersion?: string;
  readonly extensions?: readonly string[];
}

/** Publish through the connected bot's own identity, without another voice connection. */
export async function setBotAvatar(
  client: Client | HoneyVoiceClient,
  host: string,
): Promise<BotAvatarResult> {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed bundled asset URL, with no request or environment input.
  const data = await readFile(BOT_AVATAR_URL);
  if (client instanceof HoneyVoiceClient) {
    const capabilities = client.raw.serverCapabilities;
    const usesS3 = capabilities.extensions.includes(ServerExtension.S3);
    const md5 = usesS3
      ? await uploadS3Avatar(client.raw, data, {
          timeoutMs: 5000,
          signal: AbortSignal.timeout(15000),
        })
      : await uploadAvatar(client.raw, data, {
          timeoutMs: 5000,
          idleTimeoutMs: 5000,
          signal: AbortSignal.timeout(15000),
        });

    return {
      mode: usesS3 ? "s3" : "classic",
      md5,
      bytes: data.length,
      ...(capabilities.version ? { serverVersion: capabilities.version } : {}),
      extensions: [...capabilities.extensions],
    };
  }

  const md5 = createHash("md5").update(data).digest("hex");
  const info = await client.fileTransferInitUpload(
    0n,
    `/avatar_${md5}`,
    "",
    BigInt(data.length),
    true,
  );
  await client.uploadFileData(host, info, Readable.from([data]));
  await client.execCommand(`clientupdate client_flag_avatar=${md5}`, 5000);

  return { mode: "legacy", md5, bytes: data.length };
}
