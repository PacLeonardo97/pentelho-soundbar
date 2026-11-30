import { realpathSync } from "node:fs";
import { dirname, isAbsolute, relative, resolve } from "node:path";

/** Reject paths escaping an application-owned directory, including existing symlinks. */
export function assertScopedPath(root: string, filename: string) {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Canonicalization is required here to validate path containment before file access.
  const base = realpathSync(root);
  const candidate = resolve(filename);
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Canonicalization is required here to validate path containment before file access.
  const parent = realpathSync(dirname(candidate));
  const checked = resolve(parent, candidate.slice(dirname(candidate).length + 1));
  const within = (path: string) => {
    const suffix = relative(base, path);
    if (suffix === ".." || suffix.startsWith("../") || isAbsolute(suffix))
      throw new Error("Caminho fora do diretório de armazenamento");
  };

  within(checked);
  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Canonicalization is required here to validate path containment before file access.
    const existing = realpathSync(candidate);
    within(existing);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
}
