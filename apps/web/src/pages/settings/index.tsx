import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";
import { z } from "zod";

import { AutoChannelSettings } from "../../components/autoChannel/AutoChannelSettings";
import { BotAvatarSettings } from "../../components/settings/BotAvatarSettings";
import { Alert, Button, PageHeader, Panel, SectionHeading } from "../../components/ui";
import { muted } from "../../components/ui-styles";
import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { api } from "../../lib/api";

type AppSettings = {
  botName: string;
  host: string;
  port: number;
  channel: string;
  volume: number;
  musicVolume: number;
  prefix: string;
  maxUploadMb: number;
  maxDurationSeconds: number;
  ttsEnabled: boolean;
  ttsProvider: string;
  ttsLanguage: string;
  musicEnabled: boolean;
  youtubeEnabled: boolean;
  youtubeMusicEnabled: boolean;
  spotifyEnabled: boolean;
  spotifyMarket: string;
  torrentEnabled: boolean;
  videoEnabled: boolean;
  videoLocalEnabled: boolean;
  videoYoutubeEnabled: boolean;
  videoMaxStorageSizeGb: number;
};

const settingsFormSchema = z.object({
  botName: z.string().trim().min(1, "Informe o nome do bot").max(100),
  host: z
    .string()
    .trim()
    .max(255)
    .refine((value) => !value || (!value.includes("://") && !/[\s/]/.test(value)), {
      error: "Informe apenas o domínio ou IP",
    }),
  port: z.number().int().min(1).max(65535),
  channel: z.string().max(200),
  prefix: z.string().trim().min(1, "Informe o prefixo").max(50),
  volume: z.number().int().min(0).max(100),
  musicVolume: z.number().int().min(0).max(100),
  maxUploadMb: z.number().int().min(1).max(2048),
  maxDurationSeconds: z.number().int().min(1).max(86400),
  videoMaxStorageSizeGb: z.number().int().min(1).max(100000),
  ttsEnabled: z.boolean(),
  ttsProvider: z.string().max(100),
  ttsLanguage: z.string().trim().min(1).max(30),
  musicEnabled: z.boolean(),
  youtubeEnabled: z.boolean(),
  youtubeMusicEnabled: z.boolean(),
  spotifyEnabled: z.boolean(),
  spotifyMarket: z
    .string()
    .trim()
    .transform((value) => value.toUpperCase())
    .pipe(z.string().regex(/^[A-Z]{2}$/, "Use 2 letras maiúsculas (ex.: BR)")),
  torrentEnabled: z.boolean(),
  videoEnabled: z.boolean(),
  videoLocalEnabled: z.boolean(),
  videoYoutubeEnabled: z.boolean(),
});

const booleanSettings: ReadonlyArray<{
  name: keyof Pick<
    AppSettings,
    | "musicEnabled"
    | "youtubeEnabled"
    | "youtubeMusicEnabled"
    | "spotifyEnabled"
    | "videoEnabled"
    | "videoLocalEnabled"
    | "videoYoutubeEnabled"
    | "torrentEnabled"
    | "ttsEnabled"
  >;
  label: string;
  description: string;
}> = [
  {
    name: "musicEnabled",
    label: "Módulo de música",
    description: "Habilita busca, filas e reprodução de faixas musicais.",
  },
  {
    name: "youtubeEnabled",
    label: "YouTube (música)",
    description: "Permite buscar e reproduzir músicas a partir do YouTube.",
  },
  {
    name: "youtubeMusicEnabled",
    label: "YouTube Music",
    description: "Permite buscar e reproduzir faixas do YouTube Music.",
  },
  {
    name: "spotifyEnabled",
    label: "Spotify",
    description: "Habilita metadados e busca via catálogo do Spotify.",
  },
  {
    name: "videoEnabled",
    label: "Módulo de vídeo (screen sharing)",
    description: "Habilita transmissão de vídeo no canal do TeamSpeak.",
  },
  {
    name: "videoLocalEnabled",
    label: "Biblioteca local de vídeos",
    description: "Permite envio, listagem e reprodução de vídeos locais.",
  },
  {
    name: "videoYoutubeEnabled",
    label: "Vídeos do YouTube",
    description: "Permite pesquisar e transmitir vídeos diretamente do YouTube.",
  },
  {
    name: "torrentEnabled",
    label: "Vídeos por Torrent (Magnet Link)",
    description: "Permite adicionar e transmitir vídeos sob demanda via Magnet Link.",
  },
  {
    name: "ttsEnabled",
    label: "Síntese de voz (TTS)",
    description: "Habilita leitura de mensagens por voz no canal.",
  },
];

function extractEditable(data: AppSettings): AppSettings {
  return {
    botName: data.botName,
    host: data.host,
    port: data.port,
    channel: data.channel,
    volume: data.volume,
    musicVolume: data.musicVolume,
    prefix: data.prefix,
    maxUploadMb: data.maxUploadMb,
    maxDurationSeconds: data.maxDurationSeconds,
    ttsEnabled: data.ttsEnabled,
    ttsProvider: data.ttsProvider,
    ttsLanguage: data.ttsLanguage,
    musicEnabled: data.musicEnabled,
    youtubeEnabled: data.youtubeEnabled,
    youtubeMusicEnabled: data.youtubeMusicEnabled,
    spotifyEnabled: data.spotifyEnabled,
    spotifyMarket: data.spotifyMarket,
    torrentEnabled: data.torrentEnabled,
    videoEnabled: data.videoEnabled,
    videoLocalEnabled: data.videoLocalEnabled,
    videoYoutubeEnabled: data.videoYoutubeEnabled,
    videoMaxStorageSizeGb: data.videoMaxStorageSizeGb,
  };
}

export function Settings() {
  const { data } = useApi<AppSettings>("/settings");

  return (
    <>
      <PageHeader title="Configurações" />
      <BotAvatarSettings />
      {data ? (
        <GeneralSettingsForm initial={data} />
      ) : (
        <Panel>
          <p className={muted}>Carregando configurações…</p>
        </Panel>
      )}
      <AutoChannelSettings />
    </>
  );
}

function GeneralSettingsForm({ initial }: { initial: AppSettings }) {
  const qc = useQueryClient();
  const defaults = useRef(extractEditable(initial)).current;

  const save = useMutation({
    mutationFn: (body: AppSettings) => api<AppSettings>("/settings", "PATCH", body),
    onSuccess: (next) => {
      qc.setQueryData(["/settings"], next);
      void qc.invalidateQueries({ queryKey: ["/playback/status"] });
      void qc.invalidateQueries({ queryKey: ["/videos/player"] });
    },
  });

  const form = useAppForm({
    defaultValues: defaults,
    validators: { onSubmit: settingsFormSchema },
    onSubmit: async ({ value }) => {
      const normalized = {
        ...value,
        spotifyMarket: value.spotifyMarket.trim().toUpperCase(),
      };
      try {
        await save.mutateAsync(normalized);
      } catch {
        /* Error is rendered below. */
      }
    },
  });

  return (
    <Panel
      as="form"
      onSubmit={(event) => {
        event.preventDefault();
        void form.handleSubmit();
      }}
    >
      <SectionHeading
        title="Preferências gerais"
        description="As preferências são aplicadas ao salvar."
      />

      <div className="grid gap-6">
        <div>
          <h3 className="mb-4 text-sm font-semibold uppercase tracking-wide text-slate-400">
            Bot e Conexão
          </h3>
          <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
            <form.AppField name="botName">
              {(input) => <input.TextInput id="setting-bot-name" label="Nome do bot" required />}
            </form.AppField>
            <form.AppField name="channel">
              {(input) => <input.TextInput id="setting-channel" label="Canal padrão" />}
            </form.AppField>
            <form.AppField name="prefix">
              {(input) => (
                <input.TextInput id="setting-prefix" label="Prefixo de comandos" required />
              )}
            </form.AppField>
            <form.AppField name="host">
              {(input) => (
                <input.TextInput id="setting-host" label="Endereço do servidor TeamSpeak" />
              )}
            </form.AppField>
            <form.AppField name="port">
              {(input) => (
                <input.NumberInput
                  id="setting-port"
                  label="Porta do TeamSpeak"
                  min={1}
                  max={65535}
                />
              )}
            </form.AppField>
          </div>
        </div>

        <div className="border-t border-[#2c3749] pt-6">
          <h3 className="mb-4 text-sm font-semibold uppercase tracking-wide text-slate-400">
            Volume de reprodução
          </h3>
          <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
            <form.AppField name="volume">
              {(input) => (
                <input.NumberInput
                  id="setting-volume"
                  label="Volume dos sons (%)"
                  min={0}
                  max={100}
                />
              )}
            </form.AppField>
            <form.AppField name="musicVolume">
              {(input) => (
                <input.NumberInput
                  id="setting-music-volume"
                  label="Volume de música e vídeo (%)"
                  min={0}
                  max={100}
                />
              )}
            </form.AppField>
          </div>
        </div>

        <details className="rounded-lg border border-slate-600 p-4">
          <summary className="cursor-pointer font-semibold text-slate-100 focus-visible:outline-2 focus-visible:outline-indigo-300">
            Configurações avançadas de mídia e voz
          </summary>
          <p className="my-3 text-sm text-slate-300">
            Ajuste os limites de envio e armazenamento, o catálogo de música e a voz das respostas
            do bot.
          </p>
          <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
            <form.AppField name="maxUploadMb">
              {(input) => (
                <input.NumberInput
                  id="setting-max-upload"
                  label="Tamanho máximo por envio (MB)"
                  min={1}
                  max={2048}
                />
              )}
            </form.AppField>
            <form.AppField name="maxDurationSeconds">
              {(input) => (
                <input.NumberInput
                  id="setting-max-duration"
                  label="Duração máxima de áudio (s)"
                  min={1}
                  max={86400}
                />
              )}
            </form.AppField>
            <form.AppField name="videoMaxStorageSizeGb">
              {(input) => (
                <input.NumberInput
                  id="setting-video-storage"
                  label="Armazenamento de vídeo (GB)"
                  min={1}
                  max={100000}
                />
              )}
            </form.AppField>
            <form.AppField name="spotifyMarket">
              {(input) => (
                <input.TextInput
                  id="setting-spotify-market"
                  label="País do catálogo Spotify"
                  maxLength={2}
                  placeholder="BR"
                />
              )}
            </form.AppField>
            <form.AppField name="ttsProvider">
              {(input) => (
                <input.TextInput id="setting-tts-provider" label="Serviço de texto para fala" />
              )}
            </form.AppField>
            <form.AppField name="ttsLanguage">
              {(input) => (
                <input.TextInput
                  id="setting-tts-language"
                  label="Idioma das respostas faladas"
                  placeholder="pt-BR"
                />
              )}
            </form.AppField>
          </div>
        </details>

        <div className="border-t border-[#2c3749] pt-6">
          <h3 className="mb-2 text-sm font-semibold uppercase tracking-wide text-slate-400">
            Recursos habilitados
          </h3>
          <div className="divide-y divide-[#2c3749]">
            {booleanSettings.map((item) => (
              <form.AppField key={item.name} name={item.name}>
                {(input) => (
                  <input.SwitchInput
                    id={`setting-${item.name}`}
                    label={item.label}
                    description={item.description}
                    containerClassName="py-2.5"
                  />
                )}
              </form.AppField>
            ))}
          </div>
        </div>
      </div>

      <div className="mt-6 flex flex-wrap items-center gap-3">
        <Button type="submit" disabled={save.isPending}>
          {save.isPending ? "Salvando…" : "Salvar configurações"}
        </Button>
        {save.isSuccess && <Alert tone="success">Configurações salvas.</Alert>}
        {save.isError && <Alert>{(save.error as Error).message}</Alert>}
      </div>
    </Panel>
  );
}
