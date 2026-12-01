import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import {
  Client,
  type DirectorySnapshot,
  generateIdentity,
  identityFromString,
} from "@echosixhiya/teamspeak-client";
import type { BotStatus } from "@soundbot/shared";

import { TS_AUTO_RECONNECT } from "../../config/constants/teamspeak.constants.js";
import { env } from "../../config/environment.js";
import { videoConfig } from "../../config/video.js";
import { resolveVoiceAddress } from "../../voice-address.js";
import { setBotAvatar } from "./bot-avatar.js";
import { escapeTeamSpeak, HoneyVoiceClient, type VoiceClient } from "./honey-voice-client.js";
export type Message = {
  invokerID: number;
  invokerUID: string;
  invokerName: string;
  message: string;
  targetMode: number;
};
export class TeamSpeak {
  client?: VoiceClient;
  get streamClient() {
    return this.client instanceof HoneyVoiceClient ? this.client.raw : undefined;
  }
  status: BotStatus = { connected: false, channelId: null, error: null };
  snapshot: DirectorySnapshot = { channels: [], clients: [] };
  onMessage?: (message: Message) => void;
  onChange?: (type: string, payload: unknown) => void;
  private desired = false;
  private timer?: NodeJS.Timeout;
  private connecting?: Promise<void>;
  private retryDelay = 5000;
  async connect() {
    if (this.status.connected) return;
    if (this.connecting) return this.connecting;
    if (!env.host) throw new Error("TS_HOST não configurado");
    this.desired = true;
    this.connecting = this.open();
    try {
      await this.connecting;
      this.retryDelay = 5000;
    } finally {
      this.connecting = undefined;
    }
  }
  private scheduleRetry() {
    if (!TS_AUTO_RECONNECT || !this.desired || this.timer) return;

    const delay = this.retryDelay;
    this.retryDelay = Math.min(60000, delay * 2);
    this.timer = setTimeout(() => {
      this.timer = undefined;
      void this.connect().catch(() => {});
    }, delay);
  }
  private async open() {
    const file = join(env.identity, "bot.json");
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed bot.json filename under the operator-configured identity directory.
    const identity = existsSync(file)
      ? // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed bot.json filename under the operator-configured identity directory.
        identityFromString(JSON.parse(readFileSync(file, "utf8")).identity as string)
      : generateIdentity(0);
    if (identity.securityLevel() < 10) await identity.upgradeToLevel(10);
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed bot.json filename under the operator-configured identity directory.
    writeFileSync(file, JSON.stringify({ identity: identity.toString() }), { mode: 0o600 });

    const address = await resolveVoiceAddress(env.host, env.port);
    const options = {
      serverPassword: env.password || undefined,
      defaultChannel: env.channel || undefined,
      defaultChannelPassword: env.channelPassword || undefined,
    };
    const c = videoConfig.VIDEO_ENABLED
      ? new HoneyVoiceClient(identity.toString(), address, env.name, options)
      : new Client(identity, address, env.name, options);
    this.client = c;
    c.on("directorySnapshot", (s) => {
      this.snapshot = s;
      this.onChange?.("teamspeak.channels.updated", this.channels());
    });
    c.on("textMessage", (m) => {
      if (m.invokerID !== c.clientID()) this.onMessage?.(m as Message);
    });
    c.on("disconnected", (err) => {
      if (this.client !== c) return;
      this.status = { connected: false, channelId: null, error: err?.message || "desconectado" };
      this.onChange?.("bot.disconnected", this.status);
      this.client = undefined;
      this.scheduleRetry();
    });
    try {
      await c.connect();
      await Promise.race([
        c.waitConnected(),
        new Promise<never>((_resolve, reject) =>
          setTimeout(() => reject(new Error("Timeout de conexão TeamSpeak")), 30000),
        ),
      ]);
      if (!this.desired) throw new Error("Conexão cancelada");
      try {
        await c.execCommand("channelsubscribeall", 5000);
      } catch (error) {
        this.onChange?.("bot.subscribe.warning", {
          error: error instanceof Error ? error.message : String(error),
        });
      }

      if (!this.desired) throw new Error("Conexão cancelada");
      if (this.client !== c)
        throw new Error("Conexão TeamSpeak perdida durante inscrição nos canais");
      this.status = { connected: true, channelId: String(this.channelId()), error: null };
      this.onChange?.("bot.connected", this.status);
      void setBotAvatar(c, env.host)
        .then((result) => {
          if (this.client === c) this.onChange?.("bot.avatar.updated", result);
        })
        .catch((error: unknown) => {
          if (this.client === c) {
            const cause =
              error instanceof Error && error.cause
                ? error.cause instanceof Error
                  ? error.cause.message
                  : String(error.cause)
                : undefined;
            this.onChange?.("bot.avatar.warning", {
              error: error instanceof Error ? error.message : String(error),
              ...(cause ? { cause } : {}),
            });
          }
        });
    } catch (e) {
      await c.disconnect().catch(() => {});
      if (this.client === c) this.client = undefined;
      if (this.desired) this.failed(e);
      throw e;
    }
  }
  private failed(e: unknown) {
    this.status = {
      connected: false,
      channelId: null,
      error: e instanceof Error ? e.message : String(e),
    };
    this.onChange?.("bot.disconnected", this.status);
    this.scheduleRetry();
  }
  async disconnect() {
    this.desired = false;
    if (this.timer) clearTimeout(this.timer);
    this.timer = undefined;

    const client = this.client;
    this.client = undefined;
    try {
      await client?.disconnect();
    } finally {
      this.status = { connected: false, channelId: null, error: null };
      this.onChange?.("bot.disconnected", this.status);
    }
  }
  async reconnect() {
    await this.disconnect();
    await this.connect();
  }
  /** Stops retrying after an intentional idle disconnect. */
  async disconnectForIdle() {
    await this.disconnect();
  }
  channelId() {
    const live = this.client?.channelID();
    if (live) return live;

    const me = this.snapshot.clients.find((x) => x.id === this.client?.clientID());

    return me?.channelID || 0n;
  }
  channels() {
    return this.snapshot.channels.map((x) => ({
      id: String(x.id),
      name: x.name,
      parentId: String(x.parentID),
    }));
  }
  users() {
    return this.snapshot.clients
      .filter((x) => x.id !== this.client?.clientID())
      .map((x) => ({
        id: x.id,
        uid: x.uid || "",
        name: x.nickname || "",
        channelId: String(x.channelID),
      }));
  }
  async join(id: string) {
    if (!this.client) throw new Error("Bot desconectado");
    await this.client.execCommand(`clientmove clid=${this.client.clientID()} cid=${BigInt(id)}`);
    this.status.channelId = id;
    this.onChange?.("bot.channel.changed", this.status);
  }
  async reply(m: Message, text: string) {
    if (!this.client) return;

    const target = m.targetMode === 2 ? 2 : 1;
    const id = m.targetMode === 2 ? this.channelId() : BigInt(m.invokerID);

    for (let offset = 0; offset < text.length; offset += 900)
      await this.client.execCommand(
        `sendtextmessage targetmode=${target} target=${id} msg=${escapeTeamSpeak(text.slice(offset, offset + 900))}`,
      );
  }
  send(frame: Uint8Array) {
    if (!this.client || !this.status.connected) throw new Error("Bot desconectado");
    this.client.sendVoice(frame, 5);
  }
}
export const ts = new TeamSpeak();
