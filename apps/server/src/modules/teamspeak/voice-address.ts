import { lookup } from "node:dns/promises";
import { isIP } from "node:net";

/** The protocol SDK picks UDP4/UDP6 from a literal address, not from DNS. */
export async function resolveVoiceAddress(host: string, port: number): Promise<string> {
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    throw new Error("TS_PORT deve estar entre 1 e 65535");
  }

  const name = host.trim().replace(/^\[|\]$/g, "");
  if (!name || name.includes("://") || (name.includes(":") && !isIP(name))) {
    throw new Error("TS_HOST deve conter somente o domínio ou IP, sem protocolo ou porta");
  }

  const addresses = isIP(name)
    ? [{ address: name, family: isIP(name) }]
    : await lookup(name, { all: true });
  const selected =
    addresses.find((entry) => entry.family === 4) ?? addresses.find((entry) => entry.family === 6);
  if (!selected) throw new Error(`TS_HOST não resolveu para IPv4 nem IPv6`);

  return selected.family === 6 ? `[${selected.address}]:${port}` : `${selected.address}:${port}`;
}
