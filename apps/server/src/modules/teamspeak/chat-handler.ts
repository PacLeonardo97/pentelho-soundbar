import { randomUUID } from "node:crypto";

import { helpMessage, parseChatCommand } from "../../chat-commands.js";
import {
  MUSIC_MAX_PLAYLIST_SIZE,
  MUSIC_MAX_QUEUE_SIZE,
  MUSIC_SEARCH_CHAT_LIMIT,
} from "../../config/constants/music.constants.js";
import {
  classifyMusicInput,
  isMusicProviderEnabled,
  musicProviders,
  musicSearch,
  type MusicTrack,
} from "../../music.js";
import { execute, saveMusicTrack } from "../../shared/application.js";
import type { ApplicationContext } from "../../shared/application-context.js";
import { ChatHandlerRepository } from "../music/repositories/chat-handler-repository.js";
import type { VideoRequestContext } from "../video/repositories/video-collections-repository.js";
import type { VideoPlaybackService } from "../video/services/video-playback-service.js";
import { requireVideoStreaming } from "../video/services/video-stream-service.js";
export function registerChatHandler(
  { db, env, ts, playback }: ApplicationContext,
  playVideo: (input: string, request: VideoRequestContext) => Promise<void> = async () =>
    requireVideoStreaming(),
  getVideoPlayback?: () => VideoPlaybackService | undefined,
) {
  const repository = new ChatHandlerRepository(db);

  const chatMusicResults = new Map<string, MusicTrack[]>();
  const chatSearchAt = new Map<string, number>();
  ts.onMessage = (m) => {
    void handleMessage(m);
  };

  async function handleMessage(m: Parameters<NonNullable<typeof ts.onMessage>>[0]) {
    const parsed = parseChatCommand(m.message, env.prefix);
    if (!parsed) return;

    const { command: cmd, args } = parsed;
    try {
      let answer = "";
      const handlers: Record<string, () => Promise<void>> = {
        playvideo: async () => {
          await playVideo(args.join(" "), {
            requestedBy: m.invokerUID,
            requestedName: m.invokerName,
            source: "teamspeak",
            commandName: "playvideo",
          });
          answer = "Compartilhamento publicado. Abra a transmissão do bot para assistir.";
        },
        help: async () => {
          answer = helpMessage(
            env.prefix,
            repository.selectCommands().all() as Array<{ trigger: string; name: string }>,
          );
        },
        sons: async () => {
          answer =
            (repository.selectSounds().all() as { name: string }[]).map((x) => x.name).join(", ") ||
            "Nenhum som";
        },
        play: async () => {
          {
            const sound = repository.selectSounds2().get(args.join(" ")) as
              { id: number; name: string } | undefined;
            if (sound) {
              playback.enqueue({
                id: randomUUID(),
                soundId: sound.id,
                requestedBy: m.invokerUID,
                requestedName: m.invokerName,
                source: "teamspeak",
              });
              answer = `Adicionado à fila: ${sound.name}`;
            } else {
              const found = await musicSearch(args.join(" "), "all", 5);
              const chosen = found.find((x) => x.playable);
              if (!chosen) throw new Error("Nenhuma fonte de áudio disponível");

              const saved = saveMusicTrack(chosen);
              playback.enqueue({
                id: randomUUID(),
                soundId: 0,
                musicId: saved.id,
                requestedBy: m.invokerUID,
                requestedName: m.invokerName,
                commandName: "play",
                source: "teamspeak",
              });
              answer = `Adicionado à fila: ${chosen.title}`;
            }
          }
        },
        search: async () => {
          {
            const previous = chatSearchAt.get(m.invokerUID) || 0;
            if (Date.now() - previous < 5000)
              throw new Error("Aguarde 5 segundos antes de pesquisar novamente");
            chatSearchAt.set(m.invokerUID, Date.now());

            const found = await musicSearch(args.join(" "), "all", MUSIC_SEARCH_CHAT_LIMIT);
            chatMusicResults.set(m.invokerUID, found);
            answer =
              found
                .map(
                  (x, i) =>
                    `${i + 1}. ${x.title} — ${x.artist} (${x.provider}${x.playable ? "" : ", metadados"})`,
                )
                .join("\n") || "Nenhum resultado";
          }
        },
        select: async () => {
          {
            const pos = Number(args[0]) - 1;
            const found = chatMusicResults.get(m.invokerUID)?.[pos];
            if (!found) throw new Error("Resultado não encontrado; pesquise novamente");
            if (!found.playable) throw new Error("Esta fonte fornece apenas metadados");

            const saved = saveMusicTrack(found);
            playback.enqueue({
              id: randomUUID(),
              soundId: 0,
              musicId: saved.id,
              requestedBy: m.invokerUID,
              requestedName: m.invokerName,
              commandName: "select",
              source: "teamspeak",
            });
            answer = `Adicionado à fila: ${found.title}`;
          }
        },
        playlist: async () => {
          {
            const url = classifyMusicInput(args[0] || "");
            if (!url) throw new Error("URL de playlist obrigatória");

            const provider = musicProviders.find(
              (p) => p.supportsUrl(url) && isMusicProviderEnabled(p.name),
            );
            if (!provider) throw new Error("Provedor indisponível");

            const tracks = await provider.getPlaylist(url, MUSIC_MAX_PLAYLIST_SIZE);
            let count = 0;

            for (const track of tracks) {
              if (!track.playable || playback.queue.length >= MUSIC_MAX_QUEUE_SIZE) break;

              const saved = saveMusicTrack(track);
              playback.enqueue({
                id: randomUUID(),
                soundId: 0,
                musicId: saved.id,
                requestedBy: m.invokerUID,
                requestedName: m.invokerName,
                commandName: "playlist",
                source: "teamspeak",
              });
              count++;
            }

            answer = `${count} músicas adicionadas`;
          }
        },
        stop: async () => {
          if (playback.current) playback.stop();
          else if (getVideoPlayback?.()?.status.currentVideo) await getVideoPlayback()?.stop();
          else playback.stop();
          answer = "Parado";
        },
        pause: async () => {
          playback.pause();
          answer = "Pausado";
        },
        resume: async () => {
          playback.resume();
          answer = "Retomado";
        },
        shuffle: async () => {
          playback.shuffle();
          answer = "Fila embaralhada";
        },
        previous: async () => {
          playback.previous();
          answer = "Áudio anterior";
        },
        repeat: async () => {
          answer = `Repetição: ${playback.cycleRepeat()}`;
        },
        seek: async () => {
          playback.seek(Number(args[0]) * 1000);
          answer = "Posição alterada";
        },
        skip: async () => {
          if (playback.current) playback.skip();
          else if (getVideoPlayback?.()?.status.currentVideo) await getVideoPlayback?.()?.next();
          else if (playback.mediaQueue.peek()?.kind === "video") await getVideoPlayback?.()?.next();
          else playback.skip();
          answer = "Próximo";
        },
        volume: async () => {
          playback.setVolume(Number(args[0]));
          answer = `Volume ${playback.volume}`;
        },
        join: async () => {
          {
            const u = ts.users().find((x) => x.id === m.invokerID);
            if (!u) throw new Error("Usuário não encontrado");
            await ts.join(u.channelId);
            answer = "Entrei no canal";
          }
        },
        leave: async () => {
          {
            const home = ts.channels().find((x) => x.name === env.channel);
            if (!home) throw new Error("Canal padrão indisponível");
            await ts.join(home.id);
            answer = "Voltei ao canal padrão";
          }
        },
        queue: async () => {
          const labels = { video: "Vídeo", music: "Música", sound: "Som" } as const;
          answer =
            playback.mediaQueue
              .listAll()
              .map((item, index) => `${index + 1}. [${labels[item.kind]}] ${item.title}`)
              .join(", ") || "Fila vazia";
        },
        clearqueue: async () => {
          playback.clearQueue();
          answer = "Fila limpa";
        },
        nowplaying: async () => {
          const activeVideo = getVideoPlayback?.()?.status.currentVideo;
          answer = activeVideo
            ? `Vídeo: ${activeVideo.title}`
            : playback.current?.musicId
              ? `Música #${playback.current.musicId}`
              : playback.current?.soundId
                ? `Som #${playback.current.soundId}`
                : "Nada tocando";
        },
        status: async () => {
          answer = ts.status.connected
            ? `Conectado no canal ${ts.status.channelId}`
            : "Desconectado";
        },
      };
      await (
        handlers[cmd] ??
        (async () => {
          {
            const custom = repository.selectCommands2().get(cmd);
            if (custom) {
              execute(custom, m.invokerUID, "teamspeak", m.invokerName);

              const sound = repository
                .selectSounds3()
                .get((custom as { sound_id: number }).sound_id) as { name: string } | undefined;
              answer = `Adicionado à fila: ${sound?.name || cmd}`;
            }
          }
        })
      )();

      if (answer) await ts.reply(m, answer);
    } catch (e) {
      await ts.reply(m, e instanceof Error ? e.message : String(e));
    }
  }
}
