import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { mock, test } from "node:test";

import { Client, generateIdentity } from "@echosixhiya/teamspeak-client";

import { setBotAvatar } from "../src/modules/teamspeak/bot-avatar.js";

void test("avatar usa o logo original e publica na identidade do cliente existente", async () => {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository asset URL used only by this regression test.
  const original = await readFile(
    new URL("../../web/public/assets/logo/logo-colorida.png.png", import.meta.url),
  );
  const client = new Client(generateIdentity(0), "127.0.0.1:9987", "avatar-test");
  const hash = createHash("md5").update(original).digest("hex");
  const info = {
    fileTransferKey: "fixture",
    seekPosition: 0n,
    clientFileTransferID: 1,
    serverFileTransferID: 1,
    port: 30033,
  };
  const init = mock.method(client, "fileTransferInitUpload", async (...args) => {
    assert.deepEqual(args, [0n, `/avatar_${hash}`, "", BigInt(original.length), true]);

    return info;
  });
  const upload = mock.method(client, "uploadFileData", async (host, transfer, stream) => {
    assert.equal(host, "teamspeak-server");
    assert.equal(transfer, info);

    const chunks: Buffer[] = [];

    for await (const chunk of stream) chunks.push(chunk as Buffer);
    assert.deepEqual(Buffer.concat(chunks), original);
  });
  const update = mock.method(client, "execCommand", () => Promise.resolve());
  try {
    await setBotAvatar(client, "teamspeak-server");
    assert.equal(init.mock.callCount(), 1);
    assert.equal(upload.mock.callCount(), 1);
    assert.deepEqual(update.mock.calls[0]?.arguments, [
      `clientupdate client_flag_avatar=${hash}`,
      5000,
    ]);
  } finally {
    mock.restoreAll();
  }
});
