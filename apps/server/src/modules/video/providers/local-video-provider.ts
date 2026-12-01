import { spawn } from "node:child_process";

import { z } from "zod";

const probeSchema = z.object({
  format: z.object({ format_name: z.string(), duration: z.coerce.number().positive().finite() }),
  streams: z.array(
    z.object({
      codec_type: z.string(),
      width: z.number().optional(),
      height: z.number().optional(),
      avg_frame_rate: z.string().optional(),
    }),
  ),
});
export async function runMediaTool(
  binary: "ffmpeg" | "ffprobe",
  args: string[],
  signal?: AbortSignal,
  timeoutMs = 30_000,
) {
  return new Promise<string>((resolve, reject) => {
    const child = spawn(binary, args, {
      stdio: ["ignore", "pipe", "pipe"],
      signal,
      killSignal: "SIGKILL",
    });
    let output = "";
    let expired = false;
    const timer = setTimeout(() => {
      expired = true;
      child.kill("SIGKILL");
    }, timeoutMs);
    child.stdout.on("data", (data: Buffer) => {
      output += data.toString();
      if (output.length > 262144) child.kill("SIGKILL");
    });
    child.stderr.resume();
    child.once("error", (failure) => {
      clearTimeout(timer);
      reject(failure);
    });
    child.once("close", (code) => {
      clearTimeout(timer);
      if (code !== 0)
        reject(
          Object.assign(
            new Error(expired ? "Timeout ao analisar vídeo" : `Mídia inválida (${binary})`),
            { statusCode: expired ? 504 : 400 },
          ),
        );
      else resolve(output);
    });
  });
}

const formats: Record<string, { containers: string[]; mime: string }> = {
  mp4: { containers: ["mp4", "mov"], mime: "video/mp4" },
  mov: { containers: ["mov", "mp4"], mime: "video/quicktime" },
  mkv: { containers: ["matroska"], mime: "video/x-matroska" },
  webm: { containers: ["webm"], mime: "video/webm" },
  avi: { containers: ["avi"], mime: "video/x-msvideo" },
};
export class LocalVideoProvider {
  readonly name = "local";
  async inspect(file: string, extension: string, mimetype: string) {
    const format = formats[extension];
    if (!format)
      throw Object.assign(new Error("Formato de vídeo não suportado"), { statusCode: 400 });
    if (![format.mime, "application/octet-stream"].includes(mimetype))
      throw Object.assign(new Error("MIME incompatível com o formato"), { statusCode: 400 });

    const data = probeSchema.parse(
      JSON.parse(
        await runMediaTool("ffprobe", [
          "-v",
          "error",
          "-protocol_whitelist",
          "file,pipe",
          "-show_entries",
          "format=format_name,duration:stream=codec_type,width,height,avg_frame_rate",
          "-of",
          "json",
          file,
        ]),
      ),
    );
    const video = data.streams.find((stream) => stream.codec_type === "video");
    if (
      !video?.width ||
      !video.height ||
      !format.containers.some((name) => data.format.format_name.split(",").includes(name))
    )
      throw Object.assign(new Error("Conteúdo não é um vídeo compatível"), { statusCode: 400 });

    const [numerator, denominator] = (video.avg_frame_rate ?? "0/1").split("/").map(Number);

    return {
      duration: data.format.duration,
      width: video.width,
      height: video.height,
      fps: denominator ? numerator / denominator : 0,
      mime_type: format.mime,
    };
  }
  async thumbnail(file: string, target: string) {
    await runMediaTool("ffmpeg", [
      "-hide_banner",
      "-loglevel",
      "error",
      "-nostdin",
      "-protocol_whitelist",
      "file,pipe",
      "-i",
      file,
      "-frames:v",
      "1",
      "-vf",
      "scale=320:-2",
      "-y",
      target,
    ]);
  }
}
