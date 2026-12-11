/**
 * Browser microphone recorder producing canonical 16 kHz mono 16-bit RIFF/WAV base64
 * for standalone Voice Engine STT and KWS testing without TeamSpeak.
 */

export interface MicRecordingHandle {
  stop: () => Promise<{ base64: string; durationMs: number }>;
  cancel: () => void;
}

export async function startBrowserMicRecording(): Promise<MicRecordingHandle> {
  if (!navigator.mediaDevices?.getUserMedia) {
    throw new Error(
      "Captura de microfone não suportada neste navegador ou contexto HTTP inseguro.",
    );
  }

  const stream = await navigator.mediaDevices.getUserMedia({
    audio: {
      channelCount: 1,
      echoCancellation: true,
      noiseSuppression: true,
    },
  });
  const chunks: Blob[] = [];
  const recorder = new MediaRecorder(stream);

  recorder.ondataavailable = (ev) => {
    if (ev.data.size > 0) chunks.push(ev.data);
  };

  recorder.start();

  const cleanup = () => {
    for (const track of stream.getTracks()) track.stop();
  };

  return {
    cancel: () => {
      if (recorder.state !== "inactive") recorder.stop();
      cleanup();
    },
    stop: () =>
      new Promise((resolve, reject) => {
        recorder.onerror = () => {
          cleanup();
          reject(new Error("Erro durante a gravação do microfone."));
        };

        recorder.onstop = async () => {
          cleanup();
          try {
            const blob = new Blob(chunks, { type: recorder.mimeType || "audio/webm" });
            const arrayBuf = await blob.arrayBuffer();
            const audioCtx = new AudioContext();
            try {
              const decoded = await audioCtx.decodeAudioData(arrayBuf);
              const targetRate = 16_000;
              const targetLength = Math.max(1, Math.ceil(decoded.duration * targetRate));
              const offline = new OfflineAudioContext(1, targetLength, targetRate);
              const src = offline.createBufferSource();
              src.buffer = decoded;
              src.connect(offline.destination);
              src.start(0);

              const rendered = await offline.startRendering();
              const channel = rendered.getChannelData(0);
              const wavBytes = encodePcm16MonoWav(channel, targetRate);

              resolve({
                base64: uint8ToBase64(wavBytes),
                durationMs: Math.round((channel.length / targetRate) * 1000),
              });
            } finally {
              await audioCtx.close();
            }
          } catch {
            reject(new Error("Não foi possível converter o áudio gravado para WAV 16 kHz."));
          }
        };

        if (recorder.state !== "inactive") {
          recorder.stop();
        } else {
          cleanup();
          reject(new Error("Gravação já encerrada."));
        }
      }),
  };
}

function encodePcm16MonoWav(samples: Float32Array, sampleRate: number): Uint8Array {
  const dataBytes = samples.length * 2;
  const buffer = new ArrayBuffer(44 + dataBytes);
  const view = new DataView(buffer);

  writeAscii(view, 0, "RIFF");
  view.setUint32(4, 36 + dataBytes, true);
  writeAscii(view, 8, "WAVE");
  writeAscii(view, 12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  writeAscii(view, 36, "data");
  view.setUint32(40, dataBytes, true);

  let offset = 44;

  for (let i = 0; i < samples.length; i++) {
    const clamped = Math.max(-1, Math.min(1, samples[i] ?? 0));
    view.setInt16(offset, clamped < 0 ? clamped * 0x8000 : clamped * 0x7fff, true);
    offset += 2;
  }

  return new Uint8Array(buffer);
}

function writeAscii(view: DataView, offset: number, text: string) {
  for (let i = 0; i < text.length; i++) view.setUint8(offset + i, text.charCodeAt(i));
}

function uint8ToBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunkSize = 0x8000;

  for (let i = 0; i < bytes.length; i += chunkSize) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunkSize));
  }

  return btoa(binary);
}
