import { realpathSync } from "node:fs";
import { isAbsolute, relative, resolve, sep } from "node:path";

function assertContained(root, candidate) {
  const difference = relative(root, candidate);

  if (difference === ".." || difference.startsWith(`..${sep}`) || isAbsolute(difference)) {
    throw new Error(`Path escapes allowed directory: ${candidate}`);
  }

  return candidate;
}

export function resolveInside(root, ...segments) {
  return assertContained(root, resolve(root, ...segments));
}

export function realPathInside(root, candidate) {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Canonicalize the trusted root.
  const canonicalRoot = realpathSync(root);

  assertContained(root, candidate);

  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Canonicalize before verifying containment.
  const canonicalPath = realpathSync(candidate);

  return assertContained(canonicalRoot, canonicalPath);
}

export function validateIdentifier(value) {
  if (typeof value !== "string" || !/^[a-zA-Z0-9][a-zA-Z0-9:_-]*$/.test(value)) {
    throw new Error(`Invalid identifier: ${value}`);
  }

  return value;
}
