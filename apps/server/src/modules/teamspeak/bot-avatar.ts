import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { Readable } from "node:stream";

import type { Client } from "@echosixhiya/teamspeak-client";
import { uploadAvatar } from "@honeybbq/teamspeak/client";

import { HoneyVoiceClient } from "./honey-voice-client.js";

export const BOT_AVATAR_URL = new URL("../../../assets/bot-avatar.png", import.meta.url);

/** Publish through the connected bot's own identity, without another voice connection. */
export async function setBotAvatar(client: Client | HoneyVoiceClient, host: string) {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed bundled asset URL, with no request or environment input.
  const data = await readFile(BOT_AVATAR_URL);
  if (client instanceof HoneyVoiceClient) {
    await uploadAvatar(client.raw, data, {
      timeoutMs: 5000,
      idleTimeoutMs: 5000,
      signal: AbortSignal.timeout(15000),
    });

    return;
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
}
