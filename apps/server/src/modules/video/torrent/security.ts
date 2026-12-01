import { lookup } from "node:dns/promises";
import { request as httpsRequest } from "node:https";
import { BlockList, isIP } from "node:net";

import parseTorrent from "parse-torrent";

import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";

const blocked = new BlockList();

for (const [address, prefix] of [
  ["0.0.0.0", 8],
  ["10.0.0.0", 8],
  ["100.64.0.0", 10],
  ["127.0.0.0", 8],
  ["169.254.0.0", 16],
  ["172.16.0.0", 12],
  ["192.0.0.0", 24],
  ["192.0.2.0", 24],
  ["192.168.0.0", 16],
  ["198.18.0.0", 15],
  ["198.51.100.0", 24],
  ["203.0.113.0", 24],
  ["224.0.0.0", 4],
  ["240.0.0.0", 4],
] as const)
  blocked.addSubnet(address, prefix, "ipv4");

const globalV6 = new BlockList();
globalV6.addSubnet("2000::", 3, "ipv6");
blocked.addSubnet("2001:db8::", 32, "ipv6");
blocked.addSubnet("2001::", 32, "ipv6");
blocked.addSubnet("2002::", 16, "ipv6");

const MAX_TRACKERS = 32;
const MAX_WEB_SEEDS = 12;
const MAX_METADATA_SOURCES = 4;
const MAX_PEERS = 16;
const MAX_KEYWORDS = 20;
const MAX_SELECT_INDICES = 1000;
const MAX_REDIRECTS = 3;
const METADATA_FETCH_TIMEOUT_MS = 10_000;

export type DiscardedSource = {
  param: "tr" | "ws" | "as" | "xs" | "x.pe";
  reason: "invalid" | "unsupported" | "blocked";
};

export type ParsedMagnet = {
  infoHash: string;
  magnet: string;
  name?: string;
  exactLength?: number;
  fileCount?: number;
  keywords: string[];
  selectOnly: number[];
  trackers: string[];
  webSeeds: string[];
  metadataSources: string[];
  peerAddresses: string[];
  discarded: DiscardedSource[];
};

export type VerifiedMetadataSource = {
  url: string;
  hostname: string;
  address: string;
  family: 4 | 6;
};

export type ResolvedMagnetSources = {
  infoHash: string;
  magnet: string;
  trackers: string[];
  peers: string[];
  metadataSources: VerifiedMetadataSource[];
  webSeeds: string[];
  discarded: DiscardedSource[];
};

export type DnsResolver = typeof lookup;

export function publicAddress(address: string): boolean {
  const normalized = address.replace(/^\[|\]$/g, "");
  if (normalized.toLowerCase().startsWith("::ffff:")) return publicAddress(normalized.slice(7));

  const version = isIP(normalized);

  return version === 4
    ? !blocked.check(normalized, "ipv4")
    : version === 6 && globalV6.check(normalized, "ipv6") && !blocked.check(normalized, "ipv6");
}

export function torrentError(message: string, statusCode = 400) {
  return Object.assign(new Error(message), { statusCode });
}

function isBlockedHostname(hostname: string) {
  const lower = hostname.toLowerCase().replace(/\.$/, "");

  return (
    lower === "localhost" ||
    lower.endsWith(".localhost") ||
    lower.endsWith(".local") ||
    lower.endsWith(".internal")
  );
}

function parsePeerAddress(raw: string): { host: string; port: number } | null {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 260 || /[\s/@\\?#]/.test(trimmed)) return null;

  let host: string;
  let portText: string;

  if (trimmed.startsWith("[")) {
    const close = trimmed.indexOf("]:");
    if (close < 2) return null;
    host = trimmed.slice(1, close);
    portText = trimmed.slice(close + 2);
    if (isIP(host) !== 6) return null;
  } else {
    const colon = trimmed.lastIndexOf(":");
    if (colon <= 0 || trimmed.indexOf(":") !== colon) return null;
    host = trimmed.slice(0, colon);
    portText = trimmed.slice(colon + 1);
  }

  if (!/^\d{1,5}$/.test(portText)) return null;

  const port = Number(portText);
  if (!Number.isSafeInteger(port) || port < 1 || port > 65535) return null;

  return { host, port };
}

function formatPeerAddress(host: string, port: number) {
  return isIP(host) === 6 ? `[${host}]:${port}` : `${host}:${port}`;
}

function classifyHttpSource(
  target: string,
  param: "ws" | "as" | "xs",
): { ok: true; href: string } | { ok: false; discarded: DiscardedSource } {
  let url: URL;
  try {
    url = new URL(target);
  } catch {
    return { ok: false, discarded: { param, reason: "invalid" } };
  }

  if (target.length > 512 || !url.hostname || url.hash)
    return { ok: false, discarded: { param, reason: "invalid" } };

  if (url.username || url.password) return { ok: false, discarded: { param, reason: "blocked" } };

  const address = url.hostname.replace(/^\[|\]$/g, "");
  if ((isIP(address) && !publicAddress(address)) || isBlockedHostname(address))
    return { ok: false, discarded: { param, reason: "blocked" } };

  if (url.protocol !== "https:") return { ok: false, discarded: { param, reason: "unsupported" } };

  return { ok: true, href: url.href };
}

const ALLOWED_TRACKER_PROTOCOLS = new Set(["udp:", "http:", "https:", "ws:", "wss:"]);

function classifyTracker(
  target: string,
): { ok: true; href: string } | { ok: false; discarded: DiscardedSource } {
  let tracker: URL;
  try {
    tracker = new URL(target);
  } catch {
    return { ok: false, discarded: { param: "tr", reason: "invalid" } };
  }

  if (target.length > 512 || !tracker.hostname || tracker.hash)
    return { ok: false, discarded: { param: "tr", reason: "invalid" } };

  if (tracker.username || tracker.password)
    return { ok: false, discarded: { param: "tr", reason: "blocked" } };

  const address = tracker.hostname.replace(/^\[|\]$/g, "");
  if ((isIP(address) && !publicAddress(address)) || isBlockedHostname(address))
    return { ok: false, discarded: { param: "tr", reason: "blocked" } };

  if (!ALLOWED_TRACKER_PROTOCOLS.has(tracker.protocol))
    return { ok: false, discarded: { param: "tr", reason: "unsupported" } };

  if (tracker.protocol === "udp:") {
    const port = Number(tracker.port);
    if (!tracker.port || !Number.isSafeInteger(port) || port < 1 || port > 65535)
      return { ok: false, discarded: { param: "tr", reason: "invalid" } };
  } else if (tracker.port) {
    const port = Number(tracker.port);
    if (!Number.isSafeInteger(port) || port < 1 || port > 65535)
      return { ok: false, discarded: { param: "tr", reason: "invalid" } };
  }

  return { ok: true, href: tracker.href };
}

function asStringList(value: unknown): string[] {
  if (typeof value === "string") return [value];
  if (Array.isArray(value)) return value.filter((item): item is string => typeof item === "string");

  return [];
}

function extractOptionalParams(parsed: Record<string, unknown>, url: URL) {
  const rawName = typeof parsed.name === "string" ? parsed.name.trim() : "";
  const name = rawName ? rawName.slice(0, 200) : undefined;

  const rawXl = parsed.xl;
  const xlValue =
    typeof rawXl === "string" && /^\d+$/.test(rawXl)
      ? Number(rawXl)
      : typeof rawXl === "number"
        ? rawXl
        : undefined;
  const exactLength =
    xlValue !== undefined && Number.isSafeInteger(xlValue) && xlValue > 0 ? xlValue : undefined;

  const rawFc = url.searchParams.get("fc");
  const fcValue = rawFc && /^\d+$/.test(rawFc) ? Number(rawFc) : undefined;
  const fileCount =
    fcValue !== undefined && Number.isSafeInteger(fcValue) && fcValue > 0 ? fcValue : undefined;

  const keywords = asStringList(parsed.keywords)
    .map((word) => word.trim().slice(0, 64))
    .filter(Boolean)
    .slice(0, MAX_KEYWORDS);

  const selectOnly = Array.isArray(parsed.so)
    ? Array.from(
        new Set(
          (parsed.so as unknown[]).filter(
            (value): value is number =>
              typeof value === "number" && Number.isSafeInteger(value) && value >= 0,
          ),
        ),
      ).slice(0, MAX_SELECT_INDICES)
    : [];

  return { name, exactLength, fileCount, keywords, selectOnly };
}

function collectValid(
  values: string[],
  max: number,
  discarded: DiscardedSource[],
  check: (value: string) => { ok: true; href: string } | { ok: false; discarded: DiscardedSource },
) {
  const results: string[] = [];
  const seen = new Set<string>();

  for (const target of values) {
    if (results.length >= max) break;

    const checked = check(target);
    if (!checked.ok) {
      discarded.push(checked.discarded);
      continue;
    }

    if (!seen.has(checked.href)) {
      seen.add(checked.href);
      results.push(checked.href);
    }
  }

  return results;
}

function classifyPeerSource(
  rawPeer: string,
): { ok: true; href: string } | { ok: false; discarded: DiscardedSource } {
  const peer = parsePeerAddress(rawPeer);
  if (!peer) return { ok: false, discarded: { param: "x.pe", reason: "invalid" } };
  if ((isIP(peer.host) && !publicAddress(peer.host)) || isBlockedHostname(peer.host))
    return { ok: false, discarded: { param: "x.pe", reason: "blocked" } };

  return { ok: true, href: formatPeerAddress(peer.host, peer.port) };
}

function classifyMetadataSource(
  target: string,
): { ok: true; href: string } | { ok: false; discarded: DiscardedSource } {
  if (/^urn:btpk:/i.test(target))
    return { ok: false, discarded: { param: "xs", reason: "unsupported" } };

  return classifyHttpSource(target, "xs");
}

function buildSanitizedMagnet(data: Omit<ParsedMagnet, "magnet" | "discarded">) {
  const sanitized = new URL("magnet:");
  sanitized.searchParams.set("xt", `urn:btih:${data.infoHash}`);
  if (data.name) sanitized.searchParams.set("dn", data.name);
  if (data.exactLength !== undefined) sanitized.searchParams.set("xl", String(data.exactLength));
  if (data.fileCount !== undefined) sanitized.searchParams.set("fc", String(data.fileCount));
  if (data.keywords.length) sanitized.searchParams.set("kt", data.keywords.join("+"));
  if (data.selectOnly.length) sanitized.searchParams.set("so", data.selectOnly.join(","));

  for (const tracker of data.trackers) sanitized.searchParams.append("tr", tracker);

  for (const seed of data.webSeeds) sanitized.searchParams.append("ws", seed);

  for (const meta of data.metadataSources) sanitized.searchParams.append("xs", meta);

  for (const peer of data.peerAddresses) sanitized.searchParams.append("x.pe", peer);

  return canonicalMagnet(sanitized);
}

async function assertConsistentInfoHash(btihValues: string[], expected: string) {
  const normalizedHashes = new Set<string>();

  for (const xt of btihValues) {
    if (!/^urn:btih:(?:[a-f0-9]{40}|[a-z2-7]{32})$/i.test(xt))
      throw torrentError("Info hash BitTorrent v1 inválido no Magnet Link");

    try {
      const single = await parseTorrent(`magnet:?xt=${xt}`);
      if (single.infoHash) normalizedHashes.add(single.infoHash.toLowerCase());
    } catch {
      throw torrentError("Info hash BitTorrent v1 inválido no Magnet Link");
    }
  }

  if (normalizedHashes.size !== 1 || !normalizedHashes.has(expected))
    throw torrentError("Magnet Link contém múltiplos info hashes conflitantes");
}

/**
 * Parse and sanitize a Magnet Link using the project's official BitTorrent parser (`parse-torrent`).
 * Unknown parameters are ignored and never forwarded; external sources are validated individually.
 */
export async function validateMagnet(input: string): Promise<ParsedMagnet> {
  const trimmed = input.trim();
  if (!trimmed) throw torrentError("Magnet Link inválido");
  if (trimmed.length > 8192) throw torrentError("Magnet Link muito longo");

  let url: URL;
  try {
    url = new URL(trimmed);
  } catch {
    throw torrentError("Magnet Link inválido");
  }

  if (url.protocol !== "magnet:" || url.host || url.pathname)
    throw torrentError("Magnet Link inválido");

  const btihValues = url.searchParams.getAll("xt").filter((value) => /^urn:btih:/i.test(value));
  if (!btihValues.length)
    throw torrentError("Use um Magnet BitTorrent v1 com info hash (urn:btih)");

  let parsed: Awaited<ReturnType<typeof parseTorrent>> & Record<string, unknown>;
  try {
    parsed = (await parseTorrent(trimmed)) as Awaited<ReturnType<typeof parseTorrent>> &
      Record<string, unknown>;
  } catch {
    throw torrentError("Magnet Link inválido");
  }

  const infoHash = typeof parsed.infoHash === "string" ? parsed.infoHash.toLowerCase() : "";
  if (!/^[a-f0-9]{40}$/.test(infoHash))
    throw torrentError("Info hash BitTorrent v1 inválido no Magnet Link");

  await assertConsistentInfoHash(btihValues, infoHash);

  const discarded: DiscardedSource[] = [];
  const optional = extractOptionalParams(parsed, url);
  const wsList = asStringList(parsed.ws);
  const trackers = collectValid(
    asStringList(parsed.announce),
    MAX_TRACKERS,
    discarded,
    classifyTracker,
  );
  const webSeeds = collectValid(
    [...wsList, ...asStringList(parsed.as)],
    MAX_WEB_SEEDS,
    discarded,
    (target) => classifyHttpSource(target, wsList.includes(target) ? "ws" : "as"),
  );
  const metadataSources = collectValid(
    asStringList(parsed.xs),
    MAX_METADATA_SOURCES,
    discarded,
    classifyMetadataSource,
  );
  const peerAddresses = collectValid(
    asStringList(parsed.peerAddresses),
    MAX_PEERS,
    discarded,
    classifyPeerSource,
  );

  const payload = {
    infoHash,
    ...(optional.name ? { name: optional.name } : {}),
    ...(optional.exactLength !== undefined ? { exactLength: optional.exactLength } : {}),
    ...(optional.fileCount !== undefined ? { fileCount: optional.fileCount } : {}),
    keywords: optional.keywords,
    selectOnly: optional.selectOnly,
    trackers,
    webSeeds,
    metadataSources,
    peerAddresses,
  };

  return {
    ...payload,
    magnet: buildSanitizedMagnet(payload),
    discarded,
  };
}

export async function resolvePublicHost(
  hostname: string,
  resolver: DnsResolver = lookup,
  family?: 4,
): Promise<
  { ok: true; address: string; family: 4 | 6 } | { ok: false; reason: "invalid" | "blocked" }
> {
  const bare = hostname.replace(/^\[|\]$/g, "");
  const ipVersion = isIP(bare);
  if (ipVersion) {
    if (!publicAddress(bare) || (family === 4 && ipVersion !== 4))
      return { ok: false, reason: "blocked" };

    return { ok: true, address: bare, family: ipVersion as 4 | 6 };
  }

  if (isBlockedHostname(bare)) return { ok: false, reason: "blocked" };

  let records: Array<{ address: string; family: number }>;
  try {
    records = family
      ? await resolver(bare, { all: true, family })
      : await resolver(bare, { all: true });
  } catch {
    return { ok: false, reason: "invalid" };
  }

  if (!records.length) return { ok: false, reason: "invalid" };
  if (records.some((record) => !publicAddress(record.address)))
    return { ok: false, reason: "blocked" };

  return { ok: true, address: records[0]!.address, family: records[0]!.family as 4 | 6 };
}

/**
 * Resolve DNS and enforce SSRF protection for every external source in a Magnet Link.
 * Unsafe or unreachable sources are discarded individually.
 * Magnets without trackers or peers are valid and proceed to DHT/PEX discovery;
 * only magnets whose explicitly provided peer sources were all blocked by security policy fail immediately.
 */
export async function resolveMagnetSources(
  input: string,
  resolver: DnsResolver = lookup,
): Promise<ResolvedMagnetSources> {
  const parsed = await validateMagnet(input);
  const discarded: DiscardedSource[] = [...parsed.discarded];
  const trackers: string[] = [];
  const peers: string[] = [];
  const metadataSources: VerifiedMetadataSource[] = [];
  const webSeeds: string[] = [];

  for (const address of parsed.trackers) {
    const url = new URL(address);
    const resolved = await resolvePublicHost(
      url.hostname,
      resolver,
      url.protocol === "udp:" ? 4 : undefined,
    );
    if (!resolved.ok) {
      discarded.push({ param: "tr", reason: resolved.reason });
      continue;
    }

    // Pin resolved IPv4 directly for UDP trackers; keep hostname for HTTP/HTTPS/WS/WSS
    // so Host header and TLS SNI remain valid (connection-time lookup is enforced by SafeTrackerAgent).
    if (url.protocol === "udp:") url.hostname = resolved.address;
    trackers.push(url.href);
  }

  for (const rawPeer of parsed.peerAddresses) {
    const peer = parsePeerAddress(rawPeer);
    if (!peer) {
      discarded.push({ param: "x.pe", reason: "invalid" });
      continue;
    }

    const resolved = await resolvePublicHost(peer.host, resolver);
    if (!resolved.ok) {
      discarded.push({ param: "x.pe", reason: resolved.reason });
      continue;
    }

    peers.push(formatPeerAddress(resolved.address, peer.port));
  }

  for (const source of parsed.metadataSources) {
    const url = new URL(source);
    const resolved = await resolvePublicHost(url.hostname, resolver);
    if (!resolved.ok) {
      discarded.push({ param: "xs", reason: resolved.reason });
      continue;
    }

    metadataSources.push({
      url: url.href,
      hostname: url.hostname,
      address: resolved.address,
      family: resolved.family,
    });
  }

  for (const seed of parsed.webSeeds) {
    const url = new URL(seed);
    const resolved = await resolvePublicHost(url.hostname, resolver);
    if (!resolved.ok) {
      discarded.push({ param: "ws", reason: resolved.reason });
      continue;
    }

    webSeeds.push(url.href);
  }

  const peerSourceDiscards = discarded.filter(
    (item) => item.param === "tr" || item.param === "x.pe",
  );
  if (
    !trackers.length &&
    !peers.length &&
    peerSourceDiscards.length > 0 &&
    peerSourceDiscards.every((item) => item.reason === "blocked")
  )
    throw torrentError(
      "Conexão bloqueada por política de segurança: endereços privados, locais ou inseguros não são permitidos",
    );

  const runtime = new URL("magnet:");
  runtime.searchParams.set("xt", `urn:btih:${parsed.infoHash}`);
  if (parsed.name) runtime.searchParams.set("dn", parsed.name);

  for (const tracker of trackers) runtime.searchParams.append("tr", tracker);

  for (const peer of peers) runtime.searchParams.append("x.pe", peer);

  return {
    infoHash: parsed.infoHash,
    magnet: canonicalMagnet(runtime),
    trackers,
    peers,
    metadataSources,
    webSeeds,
    discarded,
  };
}

/** Backwards-compatible helper returning the sanitized, DNS-pinned runtime Magnet URI. */
export async function trackerMagnet(input: string, resolver: DnsResolver = lookup) {
  return (await resolveMagnetSources(input, resolver)).magnet;
}

/**
 * Fetch an HTTPS `.torrent` metadata file (`xs`) with strict SSRF defenses:
 * HTTPS-only, DNS-pinned public IP on every hop, manual redirect validation (<= 3 hops), and size cap.
 */
export async function fetchSafeMetadata(
  initialUrl: string,
  options: {
    signal?: AbortSignal;
    resolver?: DnsResolver;
    requester?: typeof httpsRequest;
    maxBytes?: number;
    maxRedirects?: number;
    timeoutMs?: number;
  } = {},
): Promise<Buffer> {
  const resolver = options.resolver ?? lookup;
  const requester = options.requester ?? httpsRequest;
  const maxBytes = options.maxBytes ?? TORRENT_LIMITS.metadataBytes;
  const maxRedirects = options.maxRedirects ?? MAX_REDIRECTS;
  const timeoutMs = options.timeoutMs ?? METADATA_FETCH_TIMEOUT_MS;

  let current = initialUrl;

  for (let hop = 0; hop <= maxRedirects; hop++) {
    options.signal?.throwIfAborted();

    const checked = classifyHttpSource(current, "xs");
    if (!checked.ok) throw torrentError("Fonte externa de metadados bloqueada ou inválida", 400);

    const url = new URL(checked.href);
    const resolved = await resolvePublicHost(url.hostname, resolver);
    if (!resolved.ok) throw torrentError("Fonte externa de metadados bloqueada por SSRF", 400);

    const result = await new Promise<{ redirect?: string; body?: Buffer }>((resolve, reject) => {
      const bareHost = url.hostname.replace(/^\[|\]$/g, "");
      const req = requester(
        {
          protocol: "https:",
          hostname: bareHost,
          port: url.port ? Number(url.port) : 443,
          path: `${url.pathname}${url.search}`,
          method: "GET",
          servername: isIP(bareHost) ? undefined : bareHost,
          timeout: timeoutMs,
          headers: {
            "User-Agent": "SoundBot-Torrent/1.0",
            Accept: "application/x-bittorrent, application/octet-stream",
          },
          lookup: (_host, lookupOptions, callback) => {
            if (typeof lookupOptions === "object" && lookupOptions.all) {
              callback(null, [{ address: resolved.address, family: resolved.family }]);
            } else {
              (callback as (err: null, address: string, family: number) => void)(
                null,
                resolved.address,
                resolved.family,
              );
            }
          },
        },
        (res) => {
          const status = res.statusCode ?? 0;
          if ([301, 302, 303, 307, 308].includes(status)) {
            res.resume();

            const location = res.headers.location;
            if (!location) {
              reject(torrentError("Redirecionamento inválido na fonte de metadados", 502));

              return;
            }

            try {
              resolve({ redirect: new URL(location, url).href });
            } catch {
              reject(torrentError("Redirecionamento inválido na fonte de metadados", 502));
            }

            return;
          }

          if (status !== 200) {
            res.resume();
            reject(torrentError(`Fonte de metadados respondeu HTTP ${status}`, 502));

            return;
          }

          const chunks: Buffer[] = [];
          let total = 0;
          let oversized = false;

          res.on("data", (chunk: Buffer) => {
            total += chunk.length;
            if (total > maxBytes) {
              oversized = true;

              const limitError = torrentError("Metadados excedem o limite permitido", 422);
              req.destroy(limitError);
              reject(limitError);

              return;
            }

            chunks.push(chunk);
          });
          res.once("end", () => {
            if (!oversized) resolve({ body: Buffer.concat(chunks) });
          });
          res.once("error", reject);
        },
      );

      const onAbort = () => req.destroy(new DOMException("Operação cancelada", "AbortError"));
      options.signal?.addEventListener("abort", onAbort, { once: true });

      const cleanup = () => options.signal?.removeEventListener("abort", onAbort);
      req.once("timeout", () => req.destroy(torrentError("Timeout ao buscar metadados", 504)));
      req.once("error", (error) => {
        cleanup();
        reject(error);
      });
      req.once("close", cleanup);
      req.end();
    });

    if (result.redirect) {
      current = result.redirect;
      continue;
    }

    if (result.body) return result.body;
  }

  throw torrentError("Limite de redirecionamentos excedido na fonte de metadados", 400);
}

export function safeTorrentPath(path: string) {
  return (
    typeof path === "string" &&
    path.length <= 1000 &&
    !path.includes("\\") &&
    !path.includes("\0") &&
    !/^(?:\/|[a-z]:)/i.test(path) &&
    !path.split("/").some((part) => part === ".." || part === "." || !part)
  );
}

export function safeVideoFile(path: string) {
  return safeTorrentPath(path) && /\.(mp4|mkv|webm|mov|avi)$/i.test(path);
}

function canonicalMagnet(url: URL) {
  return url.href.replace(/xt=urn%3Abtih%3A/i, "xt=urn:btih:");
}
