export interface StreamingQuality {
  width: number;
  height: number;
  fps: number;
  bitrateKbps: number;
  audioBitrateKbps: number;
}
export const videoSettingsDefaults = {
  torrentEnabled: true,
  videoEnabled: true,
  videoLocalEnabled: true,
  videoYoutubeEnabled: true,
  videoMaxStorageSizeGb: 50,
};
export const streamingQuality: StreamingQuality = {
  width: 1280,
  height: 720,
  fps: 30,
  bitrateKbps: 2000,
  audioBitrateKbps: 128,
};
export const videoDefaults = {
  maxUploadMb: 2048,
  bufferSeconds: 2,
  searchTimeoutSeconds: 10,
  streamTimeoutSeconds: 30,
};
