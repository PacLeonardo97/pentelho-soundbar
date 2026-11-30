import assert from "node:assert/strict";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { mock, test } from "node:test";

import type { Snapshot } from "../src/auto-channel.js";

const dir = mkdtempSync(join(tmpdir(), "soundbot-auto-channel-"));
process.env.DATABASE_PATH = join(dir, "db.sqlite");
process.env.SOUNDS_PATH = join(dir, "sounds");
process.env.IDENTITY_PATH = join(dir, "identity");

const { AutoChannelManager } = await import("../src/auto-channel.js");
const { ts, playback } = await import("../src/core.js");

const channels = [
  { id: "1", name: "Principal" },
  { id: "2", name: "Sala 2" },
  { id: "3", name: "Sala 3" },
];
const user = (uid: string, channelId: string) => ({ uid, channelId });
const flush = async () => {
  for (let i = 0; i < 8; i++) await Promise.resolve();
};

function setup(connected = true, getSnapshot?: () => Promise<Snapshot>) {
  mock.timers.enable({ apis: ["setTimeout", "Date"] });

  let snapshot: Snapshot = { channels, users: [] };
  const manager = new AutoChannelManager(getSnapshot ?? (async () => snapshot));
  manager.settings = {
    ...manager.settings,
    enabled: true,
    idleTimeoutSeconds: 300,
    joinDelaySeconds: 30,
    ignoredChannels: [],
    ignoredUids: [],
    disconnectWhenEmpty: true,
    selectionStrategy: "most_users",
  };
  ts.status = { connected, channelId: connected ? "1" : null, error: null };

  const joins: string[] = [];
  let connects = 0;
  let disconnects = 0;
  const oldJoin = ts.join,
    oldConnect = ts.connect,
    oldDisconnect = ts.disconnectForIdle;
  const oldSuspend = playback.suspendForIdle,
    oldResume = playback.resumeAfterIdle;
  ts.join = async (id) => {
    joins.push(id);
    ts.status.channelId = id;
  };

  ts.connect = async () => {
    connects++;
    ts.status.connected = true;
    ts.status.channelId = "1";
  };

  ts.disconnectForIdle = async () => {
    disconnects++;
    ts.status.connected = false;
    ts.status.channelId = null;
  };

  playback.suspendForIdle = () => {};

  playback.resumeAfterIdle = () => {};

  return {
    manager,
    setUsers: (users: Snapshot["users"]) => {
      snapshot = { ...snapshot, users };
    },
    joins,
    get connects() {
      return connects;
    },
    get disconnects() {
      return disconnects;
    },
    done: () => {
      manager.stop();
      ts.join = oldJoin;
      ts.connect = oldConnect;
      ts.disconnectForIdle = oldDisconnect;
      playback.suspendForIdle = oldSuspend;
      playback.resumeAfterIdle = oldResume;
      mock.timers.reset();
    },
  };
}

void test("saída inicia um único timer e retorno cancela a mudança", async () => {
  const x = setup();
  try {
    x.setUsers([user("a", "1")]);
    await x.manager.tick();
    x.setUsers([]);
    await x.manager.tick();
    await x.manager.tick();
    assert.equal(x.manager.state, "WAITING_IDLE_TIMEOUT");
    x.setUsers([user("a", "1")]);
    await x.manager.tick();
    mock.timers.tick(300_000);
    await flush();
    assert.equal(x.joins.length, 0);
    assert.equal(x.disconnects, 0);
    assert.equal(x.manager.state, "CONNECTED");
  } finally {
    x.done();
  }
});

void test("canal vazio move para o canal mais cheio, com desempate determinístico", async () => {
  const x = setup();
  try {
    x.setUsers([user("a", "2"), user("b", "2"), user("c", "3"), user("d", "3")]);
    await x.manager.tick();
    mock.timers.tick(300_000);
    await flush();
    assert.deepEqual(x.joins, ["2"]);
    assert.equal(x.disconnects, 0);
  } finally {
    x.done();
  }
});

void test("servidor vazio desconecta o cliente de áudio", async () => {
  const x = setup();
  try {
    await x.manager.tick();
    mock.timers.tick(300_000);
    await flush();
    assert.equal(x.disconnects, 1);
    assert.equal(x.manager.state, "WAITING_FOR_USERS");
  } finally {
    x.done();
  }
});

void test("reconexão usa a posição atual dos usuários após 30 segundos", async () => {
  const x = setup(false);
  try {
    x.setUsers([user("a", "2")]);
    await x.manager.tick();
    x.setUsers([user("a", "3"), user("b", "3")]);
    mock.timers.tick(30_000);
    await flush();
    assert.equal(x.connects, 1);
    assert.deepEqual(x.joins, ["3"]);
  } finally {
    x.done();
  }
});

void test("reconexão não tenta mover o bot quando já entrou no canal ocupado", async () => {
  const x = setup(false);
  try {
    x.setUsers([user("a", "1")]);
    await x.manager.tick();
    mock.timers.tick(30_000);
    await flush();
    assert.equal(x.connects, 1);
    assert.deepEqual(x.joins, []);
    assert.equal(x.disconnects, 0);
    assert.equal(x.manager.state, "CONNECTED");
  } finally {
    x.done();
  }
});

void test("falha de permissão para todos os canais mantém o cliente de áudio conectado", async () => {
  const x = setup(false);
  try {
    x.setUsers([user("a", "2")]);
    ts.join = async () => {
      throw new Error("Permissão insuficiente");
    };

    await x.manager.tick();
    mock.timers.tick(30_000);
    await flush();
    assert.equal(x.connects, 1);
    assert.equal(x.disconnects, 0);
    assert.equal(ts.status.connected, true);
    assert.equal(x.manager.state, "ERROR");
  } finally {
    x.done();
  }
});

void test("saída durante a espera cancela a reconexão; desconexão manual suspende presença", async () => {
  const x = setup(false);
  try {
    x.setUsers([user("a", "2")]);
    await x.manager.tick();
    x.setUsers([]);
    await x.manager.tick();
    mock.timers.tick(30_000);
    await flush();
    assert.equal(x.connects, 0);
    x.manager.manualDisconnect();
    x.setUsers([user("a", "2")]);
    await x.manager.tick();
    mock.timers.tick(30_000);
    await flush();
    assert.equal(x.connects, 0);
  } finally {
    x.done();
  }
});

void test("alterar configurações em runtime cancela o timer anterior e aplica o novo prazo", async () => {
  const x = setup();
  try {
    await x.manager.tick();
    x.manager.update({ ...x.manager.settings, idleTimeoutSeconds: 10 });
    await flush();
    mock.timers.tick(10_000);
    await flush();
    assert.equal(x.disconnects, 1);
    mock.timers.tick(300_000);
    await flush();
    assert.equal(x.disconnects, 1);
  } finally {
    x.done();
  }
});

void test("ignora UIDs e canais configurados", async () => {
  const x = setup();
  try {
    x.manager.settings.ignoredUids = ["bot2"];
    x.manager.settings.ignoredChannels = ["Sala 3"];
    x.setUsers([user("bot2", "1"), user("a", "2"), user("b", "3")]);
    await x.manager.tick();
    mock.timers.tick(300_000);
    await flush();
    assert.deepEqual(x.joins, ["2"]);
  } finally {
    x.done();
  }
});

void test("canal protegido falha e o próximo canal ocupado é tentado", async () => {
  const x = setup();
  try {
    x.setUsers([user("a", "2"), user("b", "2"), user("c", "3")]);

    const oldJoin = ts.join;
    ts.join = async (id) => {
      if (id === "2") throw new Error("Permissão negada");

      return oldJoin(id);
    };

    await x.manager.tick();
    mock.timers.tick(300_000);
    await flush();
    assert.deepEqual(x.joins, ["3"]);
    assert.equal(x.manager.state, "CONNECTED");
  } finally {
    x.done();
  }
});

void test("falha de conexão usa backoff e evita conexão duplicada", async () => {
  const x = setup(false);
  try {
    x.manager.settings.joinDelaySeconds = 0;
    x.setUsers([user("a", "2")]);

    let calls = 0;
    ts.connect = async () => {
      calls++;
      throw new Error("rede indisponível");
    };

    await x.manager.tick();
    mock.timers.tick(0);
    await flush();
    assert.equal(calls, 1);
    assert.equal(x.manager.state, "ERROR");
    await x.manager.tick();
    await x.manager.tick();
    mock.timers.tick(4_999);
    await flush();
    assert.equal(calls, 1);
    mock.timers.tick(1);
    await flush();
    assert.equal(calls, 2);
  } finally {
    x.done();
  }
});

void test("desconexão manual invalida uma leitura administrativa ainda em andamento", async () => {
  let resolveSnapshot!: (value: Snapshot) => void;
  const x = setup(
    false,
    () =>
      new Promise<Snapshot>((resolve) => {
        resolveSnapshot = resolve;
      }),
  );
  try {
    const pending = x.manager.tick();
    x.manager.manualDisconnect();
    resolveSnapshot({ channels, users: [user("a", "2")] });
    await pending;
    mock.timers.tick(30_000);
    await flush();
    assert.equal(x.connects, 0);
    assert.equal(x.manager.state, "MANUALLY_DISCONNECTED");
  } finally {
    x.done();
  }
});
