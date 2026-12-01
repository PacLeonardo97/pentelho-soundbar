import { lookup } from "node:dns/promises";
import { BlockList, isIP } from "node:net";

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
export function publicAddress(address: string) {
  if (address.toLowerCase().startsWith("::ffff:")) return publicAddress(address.slice(7));

  const version = isIP(address);

  return version === 4
    ? !blocked.check(address, "ipv4")
    : version === 6 && globalV6.check(address, "ipv6") && !blocked.check(address, "ipv6");
}

export function torrentError(message: string, statusCode = 400) {
  return Object.assign(new Error(message), { statusCode });
}

export function validateMagnet(input: string) {
  if (input.length > 8192) throw torrentError("Magnet Link muito longo");

  let url: URL;
  try {
    url = new URL(input);
  } catch {
    throw torrentError("Magnet Link inválido");
  }

  if (url.protocol !== "magnet:" || url.host || url.pathname)
    throw torrentError("Magnet Link inválido");

  for (const key of url.searchParams.keys())
    if (!["xt", "dn", "tr"].includes(key))
      throw torrentError("Magnet contém fontes externas não permitidas");

  const xt = url.searchParams.getAll("xt");
  if (xt.length !== 1 || !/^urn:btih:[a-f0-9]{40}$/i.test(xt[0]!))
    throw torrentError("Use um Magnet BitTorrent v1 com info hash hexadecimal de 40 caracteres");
  if (url.searchParams.getAll("tr").length > 12)
    throw torrentError("Magnet contém trackers demais");

  const infoHash = xt[0]!.slice(9).toLowerCase();
  const result = new URL("magnet:");
  result.searchParams.set("xt", `urn:btih:${infoHash}`);

  const name = url.searchParams.get("dn");
  if (name) result.searchParams.set("dn", name.slice(0, 200));

  for (const target of url.searchParams.getAll("tr")) {
    const tracker = validateTracker(target);
    result.searchParams.append("tr", tracker.href);
  }

  return { infoHash, magnet: canonicalMagnet(result) };
}

/** Only UDP trackers are enabled. Pin public IPv4 DNS results to prevent rebinding. */
export async function trackerMagnet(input: string, resolver = lookup) {
  const parsed = validateMagnet(input);
  const result = new URL(`magnet:?xt=urn:btih:${parsed.infoHash}`);
  let count = 0;

  for (const address of new URL(parsed.magnet).searchParams.getAll("tr")) {
    const url = new URL(address);
    if (url.protocol !== "udp:") continue;
    if (!url.port || Number(url.port) < 1) throw torrentError("Porta do tracker inválida");

    const records = await resolver(url.hostname, { all: true, family: 4 });
    if (!records.length || records.some((record) => !publicAddress(record.address)))
      throw torrentError("Tracker privado não permitido");
    url.hostname = records[0]!.address;
    result.searchParams.append("tr", url.href);
    count++;
  }

  if (!count)
    throw torrentError(
      "Inclua pelo menos um tracker UDP público; DHT e trackers HTTP/WebSocket estão desativados",
    );

  return canonicalMagnet(result);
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

function validateTracker(target: string) {
  let tracker: URL;
  try {
    tracker = new URL(target);
  } catch {
    throw torrentError("Tracker inválido");
  }

  if (
    tracker.username ||
    tracker.password ||
    !["udp:", "https:"].includes(tracker.protocol) ||
    !tracker.hostname ||
    target.length > 512 ||
    tracker.hash
  )
    throw torrentError("Tracker não permitido");

  const address = tracker.hostname.replace(/^\[|\]$/g, "");
  if (isIP(address) && !publicAddress(address)) throw torrentError("Tracker privado não permitido");

  return tracker;
}

function canonicalMagnet(url: URL) {
  return url.href.replace(/xt=urn%3Abtih%3A/i, "xt=urn:btih:");
}
