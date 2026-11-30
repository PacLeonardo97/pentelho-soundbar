import { EventEmitter } from "node:events";

import type {
  Client as LegacyClient,
  DirectorySnapshot,
  EventMap,
} from "@echosixhiya/teamspeak-client";
import { Codec } from "@honeybbq/teamspeak";
import { Client, parseIdentity } from "@honeybbq/teamspeak/client";

export interface VoiceClient extends Pick<
  LegacyClient,
  | "connect"
  | "waitConnected"
  | "disconnect"
  | "execCommand"
  | "clientID"
  | "channelID"
  | "sendVoice"
> {
  on<K extends keyof EventMap>(
    event: K,
    handler: EventMap[K] extends void ? () => void : (payload: EventMap[K]) => void,
  ): unknown;
}
/** Compatibility boundary: one voice socket, existing bot identity and legacy event contracts. */
export class HoneyVoiceClient implements VoiceClient {
  readonly raw: Client;
  private readonly events = new EventEmitter();
  constructor(
    identity: string,
    address: string,
    name: string,
    options: ConstructorParameters<typeof Client>[3],
  ) {
    this.raw = new Client(parseIdentity(identity), address, name, options);
    this.raw.on("textMessage", (message) =>
      this.events.emit("textMessage", {
        ...message,
        invokerID: Number(message.invokerID),
        invokerUID: String(message.invokerUID),
      }),
    );
    this.raw.on("disconnected", (event) => this.events.emit("disconnected", event.error));

    const update = () => this.events.emit("directorySnapshot", this.snapshot());
    this.raw.on("viewReady", update);
    this.raw.on("viewChanged", update);
  }
  private snapshot(): DirectorySnapshot {
    return {
      channels: [...this.raw.view.channels.values()].map((channel) => ({
        id: BigInt(channel.id),
        parentID: BigInt(channel.parentID),
        order: BigInt(channel.order),
        name: channel.name,
        description: "",
      })),
      clients: [...this.raw.view.clients.values()].map((client) => ({
        id: Number(client.id),
        channelID: BigInt(client.channelID),
        nickname: client.nickname,
        uid: client.uid || "",
        serverGroups: (client.serverGroups ?? []).map(String),
        type: client.type,
      })),
    };
  }
  async connect() {
    await this.raw.connect();
    this.events.emit("directorySnapshot", this.snapshot());
  }
  async waitConnected() {
    if (this.raw.status !== "connected") throw new Error("Cliente TeamSpeak não conectado");
  }
  async disconnect() {
    await this.raw.disconnect();
  }
  async execCommand(command: string, timeoutMs?: number) {
    await this.raw.exec(command, { timeoutMs });
  }
  clientID() {
    return Number(this.raw.clientID);
  }
  channelID() {
    return BigInt(this.raw.channelID);
  }
  sendVoice(data: Uint8Array, codec: number) {
    if (codec !== 5) throw new Error("Codec de voz não suportado");
    this.raw.sendVoice(data, Codec.OpusMusic);
  }
  on<K extends keyof EventMap>(
    event: K,
    handler: EventMap[K] extends void ? () => void : (payload: EventMap[K]) => void,
  ): this {
    this.events.on(event, handler);

    return this;
  }
}
export function escapeTeamSpeak(value: string) {
  return value.replace(
    /[\\ /|\n\r]/g,
    (char) =>
      ({ "\\": "\\\\", " ": "\\s", "/": "\\/", "|": "\\p", "\n": "\\n", "\r": "\\r" })[char]!,
  );
}
