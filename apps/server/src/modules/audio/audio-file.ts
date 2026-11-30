import { spawn } from "node:child_process";

export type AudioFileInfo = {
  durationMs: number;
  extension: "mp3" | "ogg" | "wav" | "flac" | "m4a";
  mimeType: string;
};

const allowed: Record<
  AudioFileInfo["extension"],
  { mimeType: string; formats: string[]; codecs: string[] }
> = {
  mp3: { mimeType: "audio/mpeg", formats: ["mp3"], codecs: ["mp3"] },
  ogg: { mimeType: "audio/ogg", formats: ["ogg"], codecs: ["opus", "vorbis", "flac"] },
  wav: {
    mimeType: "audio/wav",
    formats: ["wav"],
    codecs: ["pcm_s16le", "pcm_s24le", "pcm_s32le", "pcm_f32le", "pcm_f64le"],
  },
  flac: { mimeType: "audio/flac", formats: ["flac"], codecs: ["flac"] },
  m4a: { mimeType: "audio/mp4", formats: ["mov", "mp4", "m4a"], codecs: ["aac", "alac"] },
};

function badFile(message: string): Error {
  return Object.assign(new Error(message), { statusCode: 400 });
}

export async function inspectAudio(
  file: string,
  maxDurationSeconds: number,
): Promise<AudioFileInfo> {
  const output = await new Promise<string>((resolve, reject) => {
    const process = spawn(
      "ffprobe",
      [
        "-v",
        "error",
        "-show_entries",
        "format=format_name,duration:stream=codec_name,codec_type",
        "-of",
        "json",
        file,
      ],
      { stdio: ["ignore", "pipe", "pipe"] },
    );
    let stdout = "";
    let stderr = "";
    const timeout = setTimeout(() => process.kill("SIGKILL"), 15000);
    process.stdout.on("data", (chunk: Buffer) => {
      stdout += chunk.toString();
      if (stdout.length > 262144) process.kill("SIGKILL");
    });
    process.stderr.on("data", (chunk: Buffer) => {
      stderr += chunk.toString().slice(0, 1024);
    });
    process.on("error", (error: NodeJS.ErrnoException) => {
      clearTimeout(timeout);
      reject(
        Object.assign(
          new Error(
            error.code === "ENOENT"
              ? "FFprobe não encontrado. Instale FFmpeg para enviar arquivos de áudio."
              : `Falha ao executar FFprobe: ${error.message}`,
          ),
          { statusCode: 503 },
        ),
      );
    });
    process.on("close", (code) => {
      clearTimeout(timeout);
      if (code !== 0)
        reject(
          badFile(
            `Arquivo de áudio inválido: ${stderr.trim() || "FFprobe não conseguiu analisá-lo"}`,
          ),
        );
      else resolve(stdout);
    });
  });
  let data: {
    streams?: Array<{ codec_name?: string; codec_type?: string }>;
    format?: { format_name?: string; duration?: string };
  };
  try {
    data = JSON.parse(output);
  } catch {
    throw badFile("Arquivo de áudio inválido");
  }

  const streams = data.streams ?? [];
  const audio = streams.filter((stream) => stream.codec_type === "audio");
  if (audio.length !== 1 || streams.some((stream) => stream.codec_type === "video")) {
    throw badFile("O arquivo deve conter uma única faixa de áudio e nenhum vídeo");
  }

  const formats = new Set(data.format?.format_name?.split(",") ?? []);
  const match = (
    Object.entries(allowed) as Array<[AudioFileInfo["extension"], typeof allowed.mp3]>
  ).find(
    ([, spec]) =>
      spec.formats.some((format) => formats.has(format)) &&
      spec.codecs.includes(audio[0].codec_name ?? ""),
  );
  if (!match) throw badFile("Formato não aceito. Envie MP3, OGG (Opus/Vorbis), WAV, FLAC ou M4A.");

  const durationMs = Math.round(Number(data.format?.duration) * 1000);
  if (!Number.isFinite(durationMs) || durationMs < 1 || durationMs > maxDurationSeconds * 1000) {
    throw badFile(`Duração inválida ou acima do limite de ${maxDurationSeconds} segundos`);
  }

  return { durationMs, extension: match[0], mimeType: match[1].mimeType };
}
