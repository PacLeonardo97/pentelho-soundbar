import type WebTorrent from "webtorrent";
import type { Torrent as SdkTorrent } from "webtorrent";

import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";
import { publicAddress, resolveMagnetSources, type VerifiedMetadataSource } from "./security.js";

export type Torrent = SdkTorrent & {
  destroyed: boolean;
  peerAddresses?: string[];
  bitfield: { get(index: number): boolean };
  store: {
    get(
      index: number,
      options: { offset?: number; length?: number },
      callback: (error: Error | null, data?: Buffer) => void,
    ): void;
  };
};
export type Client = WebTorrent;
export type ClientFactory = (
  magnet: string,
  signal?: AbortSignal,
) => Promise<{
  client: Client;
  magnet: string;
  metadataSources?: VerifiedMetadataSource[];
  trackers?: string[];
  peers?: string[];
}>;
export const secureClient: ClientFactory = async (input, signal) => {
  const resolved = await resolveMagnetSources(input);
  signal?.throwIfAborted();

  const { default: WebTorrent } = await import("webtorrent");
  const client = new WebTorrent({
    maxConns: TORRENT_LIMITS.maxPeers,
    dht: false,
    lsd: false,
    utPex: false,
    natUpnp: false,
    natPmp: false,
    webSeeds: false,
    utp: false,
    tracker: { http: false, ws: false, udp: true },
    seedOutgoingConnections: false,
    downloadLimit: TORRENT_LIMITS.downloadBytesPerSecond,
    uploadLimit: TORRENT_LIMITS.uploadBytesPerSecond,
  });
  client.blocked = { contains: (address: string) => !publicAddress(address) };

  return {
    client,
    magnet: resolved.magnet,
    metadataSources: resolved.metadataSources,
    trackers: resolved.trackers,
    peers: resolved.peers,
  };
};

/** Pinned WebTorrent 3.0.21 adapter: its bitfield must forget LRU-evicted pieces. */
export function invalidatePiece(torrent: Torrent, index: number) {
  if (torrent.destroyed || !torrent.bitfield?.get(index)) return;

  const invalidate = Reflect.get(torrent, "_markUnverified") as unknown;
  if (typeof invalidate !== "function")
    throw new Error("WebTorrent incompatível com descarte de chunks");
  (invalidate as (index: number) => void).call(torrent, index);
  Reflect.set(torrent, "done", false);
}

export function destroyClient(client: Client) {
  return new Promise<void>((resolve) => client.destroy(() => resolve()));
}

/** Bound BEP-9 metadata before the SDK allocates its receive buffer. No protocol is implemented here. */
export function limitMetadata(torrent: Torrent) {
  torrent.on("wire", (wire) => {
    const extension = Reflect.get(wire, "ut_metadata") as
      { onExtendedHandshake: (value: { metadata_size?: number }) => void } | undefined;
    if (!extension) return;

    const original = extension.onExtendedHandshake;
    extension.onExtendedHandshake = function (value) {
      if (
        typeof value.metadata_size === "number" &&
        value.metadata_size > TORRENT_LIMITS.metadataBytes
      ) {
        wire.destroy();

        return;
      }

      original.call(this, value);
    };
  });
}
