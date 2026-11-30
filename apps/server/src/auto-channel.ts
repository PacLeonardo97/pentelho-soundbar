import { createHash } from "node:crypto";
import { Socket } from "node:net";
import { type Duplex } from "node:stream";

import ssh2, { type ClientChannel } from "ssh2";

import { db, env, playback, ts } from "./core.js";

const { Client: SshClient } = ssh2;

export type Settings = {
  enabled: boolean;
  idleTimeoutSeconds: number;
  joinDelaySeconds: number;
  pollIntervalSeconds: number;
  disconnectWhenEmpty: boolean;
  selectionStrategy: "most_users" | "first_available";
  ignoredChannels: string[];
  ignoredUids: string[];
  resumePlaybackOnReconnect: boolean;
};
export type State =
  | "DISABLED"
  | "CONNECTED"
  | "WAITING_IDLE_TIMEOUT"
  | "MOVING_CHANNEL"
  | "DISCONNECTING"
  | "WAITING_FOR_USERS"
  | "WAITING_JOIN_DELAY"
  | "CONNECTING"
  | "MANUALLY_DISCONNECTED"
  | "ERROR";
type User = { uid: string; channelId: string };
type Channel = { id: string; name: string };
export type Snapshot = { users: User[]; channels: Channel[] };

const defaults: Settings = {
  enabled: process.env.AUTO_CHANNEL_MANAGEMENT_ENABLED !== "false",
  idleTimeoutSeconds: Number(process.env.AUTO_CHANNEL_IDLE_TIMEOUT_SECONDS || 300),
  joinDelaySeconds: Number(process.env.AUTO_CHANNEL_JOIN_DELAY_SECONDS || 30),
  pollIntervalSeconds: Number(process.env.AUTO_CHANNEL_POLL_INTERVAL_SECONDS || 5),
  disconnectWhenEmpty: process.env.AUTO_CHANNEL_DISCONNECT_WHEN_EMPTY !== "false",
  selectionStrategy:
    process.env.AUTO_CHANNEL_SELECTION_STRATEGY === "first_available"
      ? "first_available"
      : "most_users",
  ignoredChannels: [],
  ignoredUids: [],
  resumePlaybackOnReconnect: false,
};
const row = db.prepare("SELECT value FROM settings WHERE key='auto_channel'").get() as
  { value: string } | undefined;
let initial = defaults;
if (row) {
  try {
    initial = { ...defaults, ...JSON.parse(row.value) };
  } catch {
    /* retain defaults */
  }
}

function decode(value: string) {
  return value
    .replace(/\\s/g, " ")
    .replace(/\\p/g, "|")
    .replace(/\\\//g, "/")
    .replace(/\\\\/g, "\\");
}

function parseRows(line: string): Record<string, string>[] {
  if (!line || line === "error id=0 msg=ok") return [];

  return line.split("|").map((part) =>
    Object.fromEntries(
      part.split(" ").map((pair) => {
        const at = pair.indexOf("=");

        return at < 0 ? [pair, ""] : [pair.slice(0, at), decode(pair.slice(at + 1))];
      }),
    ),
  );
}

type QuerySession = {
  close: () => void;
  command: (value: string) => Promise<Record<string, string>[]>;
};

let querySession: QuerySession | undefined;
const awaitFingerprint = (key: Buffer) =>
  `SHA256:${createHash("sha256").update(key).digest("base64").replace(/=+$/, "")}`;
/** An independent administrative connection remains active between polls. */
async function openQuerySession(): Promise<QuerySession> {
  const host = process.env.TS_QUERY_HOST || env.host;
  const protocol = process.env.TS_QUERY_PROTOCOL || "ssh";
  const port = Number(process.env.TS_QUERY_PORT || (protocol === "ssh" ? 10022 : 10011));
  const user = process.env.TS_QUERY_USER;
  const password = process.env.TS_QUERY_PASSWORD;
  if (!host || !user || !password)
    throw new Error(
      "Configure TS_QUERY_HOST, TS_QUERY_USER e TS_QUERY_PASSWORD para monitorar usuários sem áudio",
    );
  if (!["ssh", "raw"].includes(protocol)) throw new Error("TS_QUERY_PROTOCOL deve ser ssh ou raw");

  let stream: Duplex;
  let close: () => void;
  let owner: Socket | InstanceType<typeof SshClient>;
  if (protocol === "ssh") {
    const ssh = new SshClient();
    owner = ssh;
    close = () => ssh.end();
    await new Promise<void>((resolve, reject) => {
      ssh.once("ready", resolve);
      ssh.once("error", reject);
      ssh.connect({
        host,
        port,
        username: user,
        password,
        readyTimeout: 5000,
        hostVerifier: process.env.TS_QUERY_HOST_FINGERPRINT
          ? (key: Buffer) => awaitFingerprint(key) === process.env.TS_QUERY_HOST_FINGERPRINT
          : undefined,
      });
    }).catch((error) => {
      ssh.end();
      throw new Error(
        `Falha na conexão SSH ServerQuery ${host}:${port}: ${error instanceof Error ? error.message : String(error)}`,
      );
    });
    stream = await new Promise<ClientChannel>((resolve, reject) =>
      ssh.shell(false, (error, channel) => (error ? reject(error) : resolve(channel))),
    );
  } else {
    const socket = new Socket();
    owner = socket;
    close = () => socket.destroy();
    socket.setTimeout(5000);
    socket.setKeepAlive(true);
    await new Promise<void>((resolve, reject) => {
      socket.once("error", reject);
      socket.once("timeout", () => reject(new Error("Timeout conectando ao ServerQuery raw")));
      socket.connect(port, host, resolve);
    }).catch((error) => {
      socket.destroy();
      throw error;
    });
    stream = socket;
  }

  let buffer = "";
  const lines: string[] = [];
  const pending: Array<(line: string) => void> = [];
  stream.on("data", (chunk) => {
    buffer += chunk.toString();

    let end: number;

    while ((end = buffer.indexOf("\n")) >= 0) {
      const line = buffer.slice(0, end).trim();
      buffer = buffer.slice(end + 1);
      if (pending.length) pending.shift()!(line);
      else lines.push(line);
    }
  });

  const read = (commandName: string) =>
    new Promise<string>((resolve, reject) => {
      if (lines.length) {
        resolve(lines.shift()!);

        return;
      }

      const waiter = (line: string) => {
        clearTimeout(timer);
        resolve(line);
      };

      pending.push(waiter);

      const timer = setTimeout(() => {
        const at = pending.indexOf(waiter);
        if (at >= 0) pending.splice(at, 1);
        reject(
          new Error(`Timeout ServerQuery aguardando resposta de ${commandName} (${protocol})`),
        );
      }, 5000);
    });
  const command = async (value: string) => {
    stream.write(value + "\n");

    const data: string[] = [];

    for (;;) {
      const line = await read(value.split(" ")[0]);
      if (line.startsWith("error ")) {
        if (!line.startsWith("error id=0 ")) throw new Error(`ServerQuery: ${line}`);

        return data.flatMap(parseRows);
      }

      if (line && !line.startsWith("TS3") && !line.startsWith("Welcome")) data.push(line);
    }
  };

  const escape = (value: string) =>
    value.replace(/\\/g, "\\\\").replace(/ /g, "\\s").replace(/\|/g, "\\p").replace(/\//g, "\\/");
  try {
    if (protocol === "raw")
      await command(
        `login client_login_name=${escape(user)} client_login_password=${escape(password)}`,
      );
    await command(`use sid=${Number(process.env.TS_QUERY_SERVER_ID || 1)}`);

    const session = { close, command };
    owner.on("close", () => {
      if (querySession === session) querySession = undefined;
    });

    return session;
  } catch (error) {
    close();
    throw error;
  }
}

export async function querySnapshot(): Promise<Snapshot> {
  const session = querySession ?? (await openQuerySession());
  querySession = session;
  try {
    const clients = await session.command("clientlist -uid");
    const channels = await session.command("channellist");

    return {
      users: clients
        .filter((c) => c.client_type === "0")
        .map((c) => ({ uid: c.client_unique_identifier || "", channelId: c.cid })),
      channels: channels.map((c) => ({ id: c.cid, name: c.channel_name })),
    };
  } catch (error) {
    session.close();
    if (querySession === session) querySession = undefined;
    throw error;
  }
}

export function closeQuerySession() {
  querySession?.close();
  querySession = undefined;
}

export class AutoChannelManager {
  constructor(private readonly getSnapshot: () => Promise<Snapshot> = querySnapshot) {}
  settings: Settings = initial;
  state: State = initial.enabled ? "WAITING_FOR_USERS" : "DISABLED";
  lastReason: string | null = null;
  nextTarget: string | null = null;
  channelChangeAt: string | null = null;
  disconnectAt: string | null = null;
  reconnectAt: string | null = null;
  private snapshot: Snapshot = { users: [], channels: [] };
  private poll?: NodeJS.Timeout;
  private idle?: NodeJS.Timeout;
  private join?: NodeJS.Timeout;
  private busy = false;
  private manual = false;
  private retrySeconds = 0;
  private generation = 0;
  onEvent?: (type: string, payload: unknown) => void;
  start() {
    this.schedulePoll();
    void this.tick();
  }
  stop() {
    this.clearTimers();
    if (this.poll) clearInterval(this.poll);
    this.poll = undefined;
  }
  private emit(type: string, reason: string, from: string | null = null, to: string | null = null) {
    this.lastReason = reason;

    const payload = { reason, from, to, users: this.status().serverUsers };
    this.onEvent?.(type, payload);
    this.onEvent?.("auto_channel.status", this.status());
  }
  status() {
    const channelId = ts.status.connected ? ts.status.channelId : null;
    const channelName = this.snapshot.channels.find((c) => c.id === channelId)?.name || null;
    const ownUid = ts.snapshot.clients.find((c) => c.id === ts.client?.clientID())?.uid;

    return {
      enabled: this.settings.enabled,
      state: this.state,
      channelId,
      channelName,
      channelUsers: this.count(channelId),
      serverUsers: this.snapshot.users.filter(
        (u) => u.uid !== ownUid && !this.settings.ignoredUids.includes(u.uid),
      ).length,
      channelChangeAt: this.channelChangeAt,
      disconnectAt: this.disconnectAt,
      reconnectAt: this.reconnectAt,
      nextTarget: this.nextTarget,
      lastReason: this.lastReason,
    };
  }
  update(settings: Settings) {
    this.settings = settings;
    db.prepare(
      "INSERT INTO settings(key,value) VALUES ('auto_channel',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=CURRENT_TIMESTAMP",
    ).run(JSON.stringify(settings));
    this.clearTimers();
    this.retrySeconds = 0;
    this.schedulePoll();
    if (!settings.enabled) this.state = "DISABLED";
    else {
      this.manual = false;
      this.state = ts.status.connected ? "CONNECTED" : "WAITING_FOR_USERS";
      void this.tick();
    }

    this.onEvent?.("auto_channel.status", this.status());

    return settings;
  }
  manualDisconnect() {
    this.manual = true;
    this.clearTimers();
    this.state = "MANUALLY_DISCONNECTED";
    this.emit("auto_channel.disconnected", "Desconexão manual");
  }
  manualConnect() {
    this.manual = false;
    this.clearTimers();
    this.retrySeconds = 0;
    this.state = "CONNECTED";
    this.emit("auto_channel.reconnected", "Conexão manual");
  }
  private clearTimers() {
    this.generation++;
    if (this.idle) clearTimeout(this.idle);
    if (this.join) clearTimeout(this.join);
    this.idle = this.join = undefined;
    this.channelChangeAt = this.disconnectAt = this.reconnectAt = null;
    this.nextTarget = null;
  }
  private schedulePoll() {
    if (this.poll) clearInterval(this.poll);
    this.poll = setInterval(() => void this.tick(), this.settings.pollIntervalSeconds * 1000);
  }
  private count(id: string | null) {
    const ownUid = ts.snapshot.clients.find((c) => c.id === ts.client?.clientID())?.uid;

    return id
      ? this.snapshot.users.filter(
          (u) =>
            u.channelId === id && u.uid !== ownUid && !this.settings.ignoredUids.includes(u.uid),
        ).length
      : 0;
  }
  private targets() {
    return this.snapshot.channels
      .filter(
        (c) =>
          !this.settings.ignoredChannels.includes(c.id) &&
          !this.settings.ignoredChannels.includes(c.name),
      )
      .map((c) => ({ ...c, count: this.count(c.id) }))
      .filter((c) => c.count > 0)
      .sort((a, b) =>
        this.settings.selectionStrategy === "most_users"
          ? b.count - a.count || a.id.localeCompare(b.id, undefined, { numeric: true })
          : a.id.localeCompare(b.id, undefined, { numeric: true }),
      );
  }
  private emitPresenceChanges(previous: Map<string, string>) {
    for (const user of this.snapshot.users)
      if (user.uid && !this.settings.ignoredUids.includes(user.uid)) {
        if (!previous.has(user.uid))
          this.emit("auto_channel.user_detected", "Usuário conectado", null, user.channelId);
        else if (previous.get(user.uid) !== user.channelId)
          this.emit(
            "auto_channel.user_moved",
            "Usuário mudou de canal",
            previous.get(user.uid)!,
            user.channelId,
          );
      }

    for (const [uid, channelId] of previous)
      if (
        uid &&
        !this.settings.ignoredUids.includes(uid) &&
        !this.snapshot.users.some((u) => u.uid === uid)
      )
        this.emit("auto_channel.user_left", "Usuário desconectado", channelId);
  }
  private updateConnected(current: string) {
    if (this.join) {
      clearTimeout(this.join);
      this.join = undefined;
      this.reconnectAt = null;
    }

    if (this.count(current)) {
      if (this.idle) {
        clearTimeout(this.idle);
        this.idle = undefined;
        this.channelChangeAt = this.disconnectAt = null;
        this.nextTarget = null;
        this.emit("auto_channel.idle_cancelled", "Usuário voltou ao canal", current);
      }

      this.state = "CONNECTED";
    } else if (!this.idle) {
      this.state = "WAITING_IDLE_TIMEOUT";

      const deadline = new Date(Date.now() + this.settings.idleTimeoutSeconds * 1000).toISOString();
      this.channelChangeAt = deadline;
      if (this.settings.disconnectWhenEmpty) this.disconnectAt = deadline;
      this.nextTarget = this.targets().find((c) => c.id !== current)?.name ?? null;
      this.idle = setTimeout(() => {
        this.idle = undefined;
        void this.idleExpired();
      }, this.settings.idleTimeoutSeconds * 1000);
      this.emit("auto_channel.idle_started", "Canal do bot vazio", current);
    } else this.nextTarget = this.targets().find((c) => c.id !== current)?.name ?? null;
  }
  private updateDisconnected() {
    if (this.join && !this.targets().length) {
      clearTimeout(this.join);
      this.join = undefined;
      this.reconnectAt = null;
      this.nextTarget = null;
      this.state = "WAITING_FOR_USERS";
      this.emit("auto_channel.join_cancelled", "Usuários saíram durante a espera");
    } else if (!this.join && this.targets().length) {
      this.state = "WAITING_JOIN_DELAY";

      const waitSeconds = Math.max(this.settings.joinDelaySeconds, this.retrySeconds);
      this.reconnectAt = new Date(Date.now() + waitSeconds * 1000).toISOString();
      this.nextTarget = this.targets()[0].name;
      this.join = setTimeout(() => {
        this.join = undefined;
        void this.joinExpired();
      }, waitSeconds * 1000);
      this.emit("auto_channel.join_scheduled", "Usuário detectado");
    } else if (!this.join) this.state = "WAITING_FOR_USERS";
  }
  async tick() {
    if (!this.settings.enabled || this.manual || this.busy) return;
    this.busy = true;

    const generation = this.generation;
    try {
      const previous = new Map(this.snapshot.users.map((u) => [u.uid, u.channelId]));
      this.snapshot = await this.getSnapshot();
      if (generation !== this.generation || this.manual || !this.settings.enabled) return;

      this.emitPresenceChanges(previous);

      const liveChannel = ts.status.connected ? ts.channelId() : 0n;
      if (ts.status.connected && liveChannel && String(liveChannel) !== ts.status.channelId)
        ts.status.channelId = String(liveChannel);

      const current = ts.status.connected ? ts.status.channelId : null;
      if (current) this.updateConnected(current);
      else this.updateDisconnected();
      this.onEvent?.("auto_channel.status", this.status());
    } catch (error) {
      if (generation === this.generation) {
        this.state = "ERROR";
        this.emit("auto_channel.error", error instanceof Error ? error.message : String(error));
      }
    } finally {
      this.busy = false;
    }
  }
  private async idleExpired() {
    if (this.busy) {
      this.idle = setTimeout(() => {
        this.idle = undefined;
        void this.idleExpired();
      }, 1000);

      return;
    }

    this.busy = true;

    const generation = this.generation;
    try {
      this.snapshot = await this.getSnapshot();

      const from = ts.status.channelId;
      if (generation !== this.generation || this.manual || !this.settings.enabled) return;
      if (!from || this.count(from)) return;
      this.emit("auto_channel.idle_expired", "Canal vazio pelo tempo configurado", from);

      for (const target of this.targets().filter((c) => c.id !== from)) {
        if (generation !== this.generation || this.manual) return;
        try {
          this.state = "MOVING_CHANNEL";
          this.nextTarget = target.name;
          this.emit("auto_channel.target_selected", "Canal ocupado selecionado", from, target.id);
          await ts.join(target.id);
          if (generation !== this.generation) return;
          this.state = "CONNECTED";
          this.emit(
            "auto_channel.channel_changed",
            "Bot movido para canal ocupado",
            from,
            target.id,
          );

          return;
        } catch (error) {
          this.emit(
            "auto_channel.error",
            error instanceof Error ? error.message : String(error),
            from,
            target.id,
          );
        }
      }

      if (!this.targets().length && this.settings.disconnectWhenEmpty) {
        this.state = "DISCONNECTING";
        playback.suspendForIdle();
        await ts.disconnectForIdle();
        this.state = "WAITING_FOR_USERS";
        this.emit("auto_channel.disconnected", "Servidor vazio", from);
      } else this.state = "CONNECTED";
    } catch (error) {
      if (generation === this.generation) {
        this.state = "ERROR";
        this.emit("auto_channel.error", error instanceof Error ? error.message : String(error));
      }
    } finally {
      this.busy = false;
      if (generation === this.generation) {
        this.channelChangeAt = this.disconnectAt = null;
        this.nextTarget = null;
        this.onEvent?.("auto_channel.status", this.status());
      }
    }
  }
  private async joinOccupiedTarget(
    targets: Array<{ id: string; name: string }>,
    generation: number,
  ) {
    for (const target of targets) {
      if (generation !== this.generation || this.manual) return true;
      try {
        this.nextTarget = target.name;
        this.emit("auto_channel.target_selected", "Canal ocupado selecionado", null, target.id);
        if (ts.status.channelId !== target.id && String(ts.channelId()) !== target.id)
          await ts.join(target.id);
        ts.status.channelId = target.id;
        if (generation !== this.generation) return true;
        playback.resumeAfterIdle(this.settings.resumePlaybackOnReconnect);
        this.retrySeconds = 0;
        this.state = "CONNECTED";
        this.emit("auto_channel.reconnected", "Usuários presentes no canal", null, target.id);

        return true;
      } catch (error) {
        this.emit(
          "auto_channel.error",
          error instanceof Error ? error.message : String(error),
          null,
          target.id,
        );
      }
    }

    return false;
  }
  private async joinExpired() {
    if (this.busy) {
      this.join = setTimeout(() => {
        this.join = undefined;
        void this.joinExpired();
      }, 1000);

      return;
    }

    this.busy = true;

    const generation = this.generation;
    this.reconnectAt = null;
    try {
      this.snapshot = await this.getSnapshot();
      if (generation !== this.generation || this.manual || !this.settings.enabled) return;

      const targets = this.targets();
      if (!targets.length) {
        this.state = "WAITING_FOR_USERS";
        this.emit("auto_channel.join_cancelled", "Usuários saíram");

        return;
      }

      this.state = "CONNECTING";
      await ts.connect();
      if (generation !== this.generation || this.manual) return;

      if (await this.joinOccupiedTarget(targets, generation)) return;
      this.state = "ERROR";
      this.emit(
        "auto_channel.error",
        "Nenhum canal ocupado acessível; bot mantido no canal atual",
        ts.status.channelId,
      );
    } catch (error) {
      if (generation === this.generation) {
        await ts.disconnectForIdle().catch(() => {});
        this.retrySeconds = Math.min(300, this.retrySeconds ? this.retrySeconds * 2 : 5);
        this.state = "ERROR";
        this.emit("auto_channel.error", error instanceof Error ? error.message : String(error));
      }
    } finally {
      this.busy = false;
      if (generation === this.generation) {
        this.nextTarget = null;
        this.onEvent?.("auto_channel.status", this.status());
      }
    }
  }
}
