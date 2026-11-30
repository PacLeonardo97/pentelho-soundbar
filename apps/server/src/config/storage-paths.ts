import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

/** src/config and dist/config have the same depth below the server workspace. */
export const SERVER_ROOT = fileURLToPath(new URL("../../", import.meta.url));

/** Relative storage settings always belong to the server, regardless of cwd. */
export function storagePath(value: string | undefined, fallback: string) {
  return resolve(SERVER_ROOT, value || fallback);
}
