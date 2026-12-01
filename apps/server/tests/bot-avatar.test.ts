import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { mock, test } from "node:test";

import { Client, generateIdentity } from "@echosixhiya/teamspeak-client";
import { avatarFileName, ServerExtension, ServerFamily } from "@honeybbq/teamspeak";
import { unknownServerCapabilities } from "@honeybbq/teamspeak/client";

import { setBotAvatar } from "../src/modules/teamspeak/bot-avatar.js";
import { HoneyVoiceClient } from "../src/modules/teamspeak/honey-voice-client.js";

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
    const result = await setBotAvatar(client, "teamspeak-server");
    assert.deepEqual(result, { mode: "legacy", md5: hash, bytes: original.length });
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

void test("HoneyVoiceClient usa upload clássico quando servidor TS6 não anuncia extensão S3", async () => {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository asset URL used only by this regression test.
  const original = await readFile(
    new URL("../../web/public/assets/logo/logo-colorida.png.png", import.meta.url),
  );
  const hash = createHash("md5").update(original).digest("hex");
  const honey = new HoneyVoiceClient(
    generateIdentity(0).toString(),
    "172.18.0.2:9987",
    "avatar-test",
    {},
  );
  const commands: string[] = [];

  mock.getter(honey.raw, "serverCapabilities", () => ({
    ...unknownServerCapabilities(),
    version: "6.0.0-beta13.1",
    major: 6,
    family: ServerFamily.TS6,
    uidAlgorithm: "sha256" as const,
    extensions: [ServerExtension.FileTime, ServerExtension.StreamP2P],
  }));
  mock.method(honey.raw, "send", async (request: { command: string; params?: unknown }) => {
    commands.push(request.command);
    if (request.command === "ftinitupload")
      return [
        {
          ftkey: "classic-key",
          port: "30033",
          seekpos: "0",
          clientftfid: "1",
          serverftfid: "2",
        },
      ];
    if (request.command === "ftgetfileinfo") return [{ size: String(original.length) }];

    return [];
  });

  const upload = mock.method(
    honey.raw,
    "uploadFileData",
    async (
      host: string,
      info: { port: number; fileTransferKey: string },
      stream: AsyncIterable<Uint8Array>,
    ) => {
      assert.equal(host, "172.18.0.2");
      assert.equal(info.port, 30033);
      assert.equal(info.fileTransferKey, "classic-key");

      const chunks: Buffer[] = [];

      for await (const chunk of stream) chunks.push(Buffer.from(chunk));
      assert.deepEqual(Buffer.concat(chunks), original);
    },
  );

  try {
    const result = await setBotAvatar(honey, "teamspeak-server");
    assert.deepEqual(result, {
      mode: "classic",
      md5: hash,
      bytes: original.length,
      serverVersion: "6.0.0-beta13.1",
      extensions: [ServerExtension.FileTime, ServerExtension.StreamP2P],
    });
    assert.equal(upload.mock.callCount(), 1);
    assert.deepEqual(commands, ["ftinitupload", "ftgetfileinfo", "clientupdate"]);
  } finally {
    mock.restoreAll();
  }
});

void test("HoneyVoiceClient usa upload S3 quando servidor TS6 anuncia extensão s3", async () => {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository asset URL used only by this regression test.
  const original = await readFile(
    new URL("../../web/public/assets/logo/logo-colorida.png.png", import.meta.url),
  );
  const hash = createHash("md5").update(original).digest("hex");
  const honey = new HoneyVoiceClient(
    generateIdentity(0).toString(),
    "172.18.0.2:9987",
    "avatar-test",
    {},
  );
  const commands: string[] = [];

  mock.getter(honey.raw, "serverCapabilities", () => ({
    ...unknownServerCapabilities(),
    version: "6.0.0-beta13.1",
    major: 6,
    family: ServerFamily.TS6,
    uidAlgorithm: "sha256" as const,
    extensions: [ServerExtension.FileTime, ServerExtension.StreamP2P, ServerExtension.S3],
  }));

  const expectedKey = `/${avatarFileName(honey.raw.uid)}`;
  mock.method(honey.raw, "send", async (request: { command: string; rows?: unknown }) => {
    commands.push(request.command);
    if (request.command === "s3ft_getpresignedurl")
      return [{ key: expectedKey, url: "https://s3.example.invalid/presigned-avatar" }];
    if (request.command === "s3ft_upload_done_notification") return [{ success: "1" }];

    return [];
  });

  const fetchMock = mock.method(
    globalThis,
    "fetch",
    async (input: string | URL | Request, init?: RequestInit) => {
      assert.equal(String(input), "https://s3.example.invalid/presigned-avatar");
      assert.equal(init?.method, "PUT");
      assert.ok(init?.body instanceof Uint8Array);
      assert.deepEqual(Buffer.from(init.body), original);

      return new Response(null, { status: 200, headers: { etag: `"${hash}"` } });
    },
  );

  try {
    const result = await setBotAvatar(honey, "teamspeak-server");
    assert.deepEqual(result, {
      mode: "s3",
      md5: hash,
      bytes: original.length,
      serverVersion: "6.0.0-beta13.1",
      extensions: [ServerExtension.FileTime, ServerExtension.StreamP2P, ServerExtension.S3],
    });
    assert.equal(fetchMock.mock.callCount(), 1);
    assert.deepEqual(commands, [
      "s3ft_getpresignedurl",
      "s3ft_upload_done_notification",
      "clientupdate",
    ]);
  } finally {
    mock.restoreAll();
  }
});
