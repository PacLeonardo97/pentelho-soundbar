import assert from "node:assert/strict";
import { generateKeyPairSync } from "node:crypto";
import { mkdtempSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import type { ServerConnection } from "ssh2";
import ssh2 from "ssh2";

const { Server: SshServer } = ssh2;

const dir = mkdtempSync(join(tmpdir(), "soundbot-query-"));
process.env.DATABASE_PATH = join(dir, "db.sqlite");
process.env.SOUNDS_PATH = join(dir, "sounds");
process.env.IDENTITY_PATH = join(dir, "identity");

const { querySnapshot, closeQuerySession } = await import("../src/auto-channel.js");

void test("ServerQuery filtra ServerQuery, interpreta canais e mantém conexão entre polls", async () => {
  let connections = 0;
  const server = createServer((socket) => {
    connections++;
    socket.write("TS3\nWelcome to TeamSpeak\n");

    let buffer = "";
    socket.on("data", (chunk) => {
      buffer += chunk.toString();

      let end: number;

      while ((end = buffer.indexOf("\n")) >= 0) {
        const line = buffer.slice(0, end).trim();
        buffer = buffer.slice(end + 1);
        if (line.startsWith("clientlist"))
          socket.write(
            "clid=1 cid=2 client_type=0 client_unique_identifier=uid-a|clid=2 cid=1 client_type=1 client_unique_identifier=query\nerror id=0 msg=ok\n",
          );
        else if (line.startsWith("channellist"))
          socket.write(
            "cid=1 channel_name=Principal|cid=2 channel_name=Sala\\s2\nerror id=0 msg=ok\n",
          );
        else socket.write("error id=0 msg=ok\n");
      }
    });
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));

  const address = server.address();
  assert.ok(address && typeof address !== "string");
  process.env.TS_QUERY_HOST = "127.0.0.1";
  process.env.TS_QUERY_PORT = String(address.port);
  process.env.TS_QUERY_PROTOCOL = "raw";
  process.env.TS_QUERY_USER = "test";
  process.env.TS_QUERY_PASSWORD = "secret";
  try {
    const first = await querySnapshot();
    const second = await querySnapshot();
    assert.deepEqual(first.users, [{ uid: "uid-a", channelId: "2" }]);
    assert.equal(first.channels[1].name, "Sala 2");
    assert.deepEqual(second, first);
    assert.equal(connections, 1);
  } finally {
    closeQuerySession();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
});

void test("ServerQuery SSH autentica e consulta na porta 10022 sem login em texto", async () => {
  const key = generateKeyPairSync("rsa", { modulusLength: 2048 }).privateKey.export({
    type: "pkcs1",
    format: "pem",
  });
  const commands: string[] = [];
  const clients = new Set<ServerConnection>();
  const server = new SshServer({ hostKeys: [key] }, (client) => {
    clients.add(client);
    client.on("close", () => clients.delete(client));
    client.on("authentication", (ctx) =>
      ctx.method === "password" && ctx.username === "test" && ctx.password === "secret"
        ? ctx.accept()
        : ctx.reject(),
    );
    client.on("ready", () =>
      client.on("session", (accept) => {
        accept().on("shell", (acceptShell) => {
          const stream = acceptShell();
          let buffer = "";
          stream.on("data", (chunk) => {
            buffer += chunk.toString();

            let end: number;

            while ((end = buffer.indexOf("\n")) >= 0) {
              const line = buffer.slice(0, end).trim();
              buffer = buffer.slice(end + 1);
              commands.push(line);
              if (line.startsWith("clientlist"))
                stream.write(
                  "clid=1 cid=2 client_type=0 client_unique_identifier=uid-a\nerror id=0 msg=ok\n",
                );
              else if (line.startsWith("channellist"))
                stream.write("cid=2 channel_name=Sala\\s2\nerror id=0 msg=ok\n");
              else stream.write("error id=0 msg=ok\n");
            }
          });
        });
      }),
    );
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));

  const address = server.address();
  assert.ok(address && typeof address !== "string");
  process.env.TS_QUERY_PROTOCOL = "ssh";
  process.env.TS_QUERY_PORT = String(address.port);
  try {
    const result = await querySnapshot();
    assert.deepEqual(result.users, [{ uid: "uid-a", channelId: "2" }]);
    assert.deepEqual(commands, ["use sid=1", "clientlist -uid", "channellist"]);
  } finally {
    closeQuerySession();

    for (const client of clients) client.end();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
});
