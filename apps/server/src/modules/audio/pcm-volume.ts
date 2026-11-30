export function applyPcmVolume(pcm: Buffer, percent: number): Buffer {
  if (percent >= 100) return pcm;

  const output = Buffer.allocUnsafe(pcm.length);
  const gain = Math.max(0, Math.min(100, percent)) / 100;

  for (let offset = 0; offset < pcm.length; offset += 2) {
    output.writeInt16LE(Math.round(pcm.readInt16LE(offset) * gain), offset);
  }

  return output;
}
