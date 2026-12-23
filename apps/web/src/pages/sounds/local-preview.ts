let stopCurrent: (() => void) | undefined;

export function claimPreview(stop: () => void) {
  stopCurrent?.();
  stopCurrent = stop;
}

export function releasePreview(stop: () => void) {
  if (stopCurrent === stop) stopCurrent = undefined;
}
