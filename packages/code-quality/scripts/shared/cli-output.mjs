import { format } from "node:util";

export function writeOutput(...args) {
  process.stdout.write(`${format(...args)}\n`);
}
