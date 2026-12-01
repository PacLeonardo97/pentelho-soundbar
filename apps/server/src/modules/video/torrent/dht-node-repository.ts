import { isIP } from "node:net";

import type Database from "better-sqlite3";

import { TORRENT_DHT } from "../../../config/constants/torrent.constants.js";
import { publicAddress } from "./security.js";

export type PublicDhtNode = { host: string; port: number };
export type DhtNodeSource = "dht" | "peer_port" | "bootstrap";

/** Parse and validate a `host:port` string or `{ host, port }` object as a public IPv4 DHT node. */
export function parsePublicIpv4Node(entry: unknown): PublicDhtNode | null {
  let host: string | undefined;
  let port: number | undefined;

  if (typeof entry === "string") {
    const colon = entry.lastIndexOf(":");
    if (colon <= 0) return null;
    host = entry.slice(0, colon).trim();
    port = Number(entry.slice(colon + 1));
  } else if (entry && typeof entry === "object") {
    const record = entry as { host?: unknown; address?: unknown; port?: unknown };
    host =
      typeof record.host === "string"
        ? record.host.trim()
        : typeof record.address === "string"
          ? record.address.trim()
          : undefined;
    port = typeof record.port === "number" ? record.port : undefined;
  }

  if (
    !host ||
    port === undefined ||
    !Number.isInteger(port) ||
    port < 1 ||
    port > 65535 ||
    isIP(host) !== 4 ||
    !publicAddress(host)
  ) {
    return null;
  }

  return { host, port };
}

export type DhtNodeStore = {
  loadCandidates(limit?: number): { nodes: PublicDhtNode[]; discarded: number };
  upsertMany(rawNodes: unknown[], source?: DhtNodeSource): { saved: number; discarded: number };
  markRestored(nodes: PublicDhtNode[]): void;
  recordFailure(node: PublicDhtNode): boolean;
  prune(options?: { maxAgeDays?: number; maxNodes?: number; maxFailures?: number }): number;
  count(): number;
};

/**
 * SQLite-backed DHT routing-table node repository.
 * Dynamically builds, refreshes, and prunes verified public IPv4 DHT nodes across restarts
 * so SoundBot progressively reduces dependence on public bootstrap servers.
 */
export class DhtNodeRepository implements DhtNodeStore {
  constructor(private readonly db: Database.Database) {}

  loadCandidates(limit: number = TORRENT_DHT.maxRestoreNodes): {
    nodes: PublicDhtNode[];
    discarded: number;
  } {
    const rows = this.db
      .prepare(
        `SELECT host, port
         FROM dht_nodes
         WHERE failure_count < ?
           AND last_seen_at >= datetime('now', ?)
         ORDER BY last_seen_at DESC, success_count DESC
         LIMIT ?`,
      )
      .all(TORRENT_DHT.maxNodeFailures, `-${TORRENT_DHT.maxNodeAgeDays} days`, limit) as Array<{
      host: string;
      port: number;
    }>;

    const nodes: PublicDhtNode[] = [];
    const seen = new Set<string>();
    const invalid: Array<{ host: string; port: number }> = [];

    for (const row of rows) {
      const parsed = parsePublicIpv4Node(row);
      if (!parsed) {
        invalid.push(row);
        continue;
      }

      const key = `${parsed.host}:${parsed.port}`;
      if (!seen.has(key)) {
        seen.add(key);
        nodes.push(parsed);
      }
    }

    if (invalid.length) {
      const del = this.db.prepare("DELETE FROM dht_nodes WHERE host = ? AND port = ?");
      this.db.transaction(() => {
        for (const item of invalid) del.run(item.host, item.port);
      })();
    }

    return { nodes, discarded: invalid.length };
  }

  upsertMany(
    rawNodes: unknown[],
    source: DhtNodeSource = "dht",
  ): { saved: number; discarded: number } {
    const valid: PublicDhtNode[] = [];
    const seen = new Set<string>();
    let discarded = 0;

    for (const entry of rawNodes) {
      const parsed = parsePublicIpv4Node(entry);
      if (!parsed) {
        discarded++;
        continue;
      }

      const key = `${parsed.host}:${parsed.port}`;
      if (!seen.has(key)) {
        seen.add(key);
        valid.push(parsed);
      }
    }

    if (!valid.length) return { saved: 0, discarded };

    const upsert = this.db.prepare(
      `INSERT INTO dht_nodes (host, port, source, first_seen_at, last_seen_at, success_count, failure_count)
       VALUES (?, ?, ?, datetime('now'), datetime('now'), 1, 0)
       ON CONFLICT(host, port) DO UPDATE SET
         source = excluded.source,
         last_seen_at = datetime('now'),
         success_count = dht_nodes.success_count + 1,
         failure_count = 0`,
    );

    this.db.transaction(() => {
      for (const node of valid) upsert.run(node.host, node.port, source);
    })();

    return { saved: valid.length, discarded };
  }

  markRestored(nodes: PublicDhtNode[]): void {
    if (!nodes.length) return;

    const stmt = this.db.prepare(
      "UPDATE dht_nodes SET last_restored_at = datetime('now') WHERE host = ? AND port = ?",
    );
    this.db.transaction(() => {
      for (const node of nodes) stmt.run(node.host, node.port);
    })();
  }

  recordFailure(node: PublicDhtNode): boolean {
    const result = this.db
      .prepare(
        `UPDATE dht_nodes
         SET failure_count = failure_count + 1
         WHERE host = ? AND port = ?`,
      )
      .run(node.host, node.port);

    if (result.changes === 0) return false;

    const removed = this.db
      .prepare("DELETE FROM dht_nodes WHERE host = ? AND port = ? AND failure_count >= ?")
      .run(node.host, node.port, TORRENT_DHT.maxNodeFailures);

    return removed.changes > 0;
  }

  prune(options?: { maxAgeDays?: number; maxNodes?: number; maxFailures?: number }): number {
    const maxAgeDays = options?.maxAgeDays ?? TORRENT_DHT.maxNodeAgeDays;
    const maxNodes = options?.maxNodes ?? TORRENT_DHT.maxPersistedNodes;
    const maxFailures = options?.maxFailures ?? TORRENT_DHT.maxNodeFailures;
    let removed = 0;

    this.db.transaction(() => {
      // 1. Remove stale or repeatedly failing nodes
      removed += this.db
        .prepare(
          `DELETE FROM dht_nodes
           WHERE failure_count >= ?
              OR last_seen_at < datetime('now', ?)`,
        )
        .run(maxFailures, `-${maxAgeDays} days`).changes;

      // 2. Remove any non-public or malformed entries (defense in depth)
      const all = this.db.prepare("SELECT host, port FROM dht_nodes").all() as Array<{
        host: string;
        port: number;
      }>;
      const del = this.db.prepare("DELETE FROM dht_nodes WHERE host = ? AND port = ?");

      for (const row of all) {
        if (!parsePublicIpv4Node(row)) {
          removed += del.run(row.host, row.port).changes;
        }
      }

      // 3. Enforce bounded capacity keeping the freshest, most reliable nodes
      removed += this.db
        .prepare(
          `DELETE FROM dht_nodes
           WHERE (host, port) NOT IN (
             SELECT host, port
             FROM dht_nodes
             ORDER BY last_seen_at DESC, success_count DESC
             LIMIT ?
           )`,
        )
        .run(maxNodes).changes;
    })();

    return removed;
  }

  count(): number {
    const row = this.db.prepare("SELECT COUNT(*) AS total FROM dht_nodes").get() as {
      total: number;
    };

    return row.total;
  }
}
