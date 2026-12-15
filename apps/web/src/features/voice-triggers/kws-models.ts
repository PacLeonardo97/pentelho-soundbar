import type { VoiceModelInfo } from "../../types/voiceTriggers";

/** Matches the native detector's current and legacy template naming conventions. */
export function kwsWord(id: string) {
  const stem = id.replace(/\.wav$/i, "");
  const separator = stem.indexOf("__");

  const word =
    separator >= 0
      ? stem.slice(0, separator).replaceAll("_", " ")
      : (stem.split(/[_\-.]/)[0] ?? stem);

  return word.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().trim();
}

export function groupKwsModels(models: VoiceModelInfo[]) {
  const groups = new Map<string, VoiceModelInfo[]>();

  for (const model of models) {
    if (model.provider !== "native_kws" || !model.installed) continue;

    const word = kwsWord(model.id);
    const samples = groups.get(word) ?? [];
    samples.push(model);
    groups.set(word, samples);
  }

  return Array.from(groups, ([word, samples]) => ({ word, samples }));
}

export function readKwsFile(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(",")[1] ?? "");
    reader.onerror = () => reject(new Error(`Não foi possível ler ${file.name}`));
    reader.readAsDataURL(file);
  });
}
