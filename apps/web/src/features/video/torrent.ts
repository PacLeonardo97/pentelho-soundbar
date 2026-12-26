import type {
  PaginatedResponse,
  TorrentFileItem,
  TorrentMetadata,
  VideoMediaTarget,
} from "@soundbot/shared";
import { useSelector } from "@tanstack/react-form";
import {
  keepPreviousData,
  skipToken,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { z } from "zod";

import { useAppForm } from "../../forms/form";
import { api } from "../../lib/api";
import { mediaTargetLabel } from "../../lib/media-target";
import { isValidMagnetLink } from "../../lib/video-validation";
import { useFeatureUI } from "../../state/feature-ui";

const magnetSchema = z
  .string()
  .trim()
  .min(1)
  .max(8192)
  .refine(isValidMagnetLink, "Informe um Magnet Link BitTorrent válido (magnet:?xt=urn:btih:…).");

const targetSchema = z.enum(["web", "teamspeak", "discord"]);

export function useTorrentForm(
  defaultTarget: VideoMediaTarget,
  onQueued: (target: VideoMediaTarget) => void,
) {
  const client = useQueryClient();
  const controller = useRef<AbortController | null>(null);
  const resolvedMagnet = useRef("");
  const [resolutionId, setResolutionId] = useState<string | null>(null);
  const [page, setPage] = useState(1);
  const resolve = useMutation({
    mutationFn: async (magnet: string) => {
      const normalized = magnet.trim();
      if (!magnetSchema.safeParse(normalized).success)
        throw new Error("Informe um Magnet Link BitTorrent válido (magnet:?xt=urn:btih:…).");
      controller.current?.abort();
      controller.current = new AbortController();

      return api<TorrentMetadata>(
        "/videos/torrent/resolve",
        "POST",
        { magnet: normalized },
        { signal: controller.current.signal },
      );
    },
    onSuccess: (value, magnet) => {
      if (form.state.values.magnet !== magnet) return;
      client.setQueryData(["/videos/torrent/resolved", value.resolutionId], value);
      resolvedMagnet.current = magnet;
      setResolutionId(value.resolutionId);
      setPage(1);
      form.setFieldValue(
        "fileIndex",
        value.declaredOnly
          ? "-1"
          : value.files.meta.total === 1
            ? String(value.files.data[0]!.index)
            : "",
      );
    },
  });
  const enqueue = useMutation({
    mutationFn: (value: {
      resolutionId: string;
      fileIndex: number;
      title?: string;
      description?: string;
      target: VideoMediaTarget;
    }) => api("/videos/queue", "POST", { provider: "torrent", ...value }),
    onSuccess: async (_result, variables) => {
      await Promise.all(
        ["/queue", "/videos/queue", "/videos/player", "/videos/history", "/history"].map((key) =>
          client.invalidateQueries({ queryKey: [key] }),
        ),
      );
      useFeatureUI
        .getState()
        .setVideoNotice(`Vídeo adicionado à fila de ${mediaTargetLabel(variables.target)}.`);
      onQueued(variables.target);
    },
  });
  const form = useAppForm({
    defaultValues: {
      magnet: "",
      title: "",
      description: "",
      fileIndex: "",
      target: defaultTarget,
    },
    validators: {
      onSubmit: z.object({
        magnet: magnetSchema,
        title: z.string().max(200),
        description: z.string().max(5000),
        fileIndex: z.string().regex(/^(?:-1|\d+)$/),
        target: targetSchema,
      }),
    },
    onSubmit: async ({ value }) => {
      if (!resolutionId || resolvedMagnet.current !== value.magnet) return;
      try {
        await enqueue.mutateAsync({
          resolutionId,
          fileIndex: Number(value.fileIndex),
          title: value.title.trim() || undefined,
          description: value.description.trim() || undefined,
          target: value.target,
        });
      } catch {
        /* Mutation error is displayed in the form. */
      }
    },
  });
  const magnet = useSelector(form.store, (state) => state.values.magnet);
  const target = useSelector(form.store, (state) => state.values.target);
  useEffect(() => {
    controller.current?.abort();
  }, [magnet]);
  useEffect(() => () => controller.current?.abort(), []);

  const selectedIndex = useSelector(form.store, (state) => state.values.fileIndex);
  const selectedFile = client
    .getQueriesData<PaginatedResponse<TorrentFileItem>>({
      queryKey: ["/videos/torrent/files", resolutionId],
    })
    .flatMap(([, page]) => page?.data ?? [])
    .find((file) => String(file.index) === selectedIndex);
  const metadata = useQuery<TorrentMetadata>({
    queryKey: ["/videos/torrent/resolved", resolutionId],
    queryFn: skipToken,
  }).data;
  const files = useQuery({
    queryKey: ["/videos/torrent/files", resolutionId, page],
    queryFn: ({ signal }) =>
      api<PaginatedResponse<TorrentFileItem>>(
        `/videos/torrent/resolutions/${resolutionId}/files?page=${page}&limit=20`,
        "GET",
        undefined,
        { signal },
      ),
    enabled: Boolean(resolutionId),
    initialData: page === 1 ? metadata?.files : undefined,
    placeholderData: keepPreviousData,
    staleTime: 60000,
  });

  return {
    form,
    target,
    resolve: () => resolve.mutate(form.state.values.magnet),
    resolving: resolve.isPending,
    pending: enqueue.isPending,
    error: resolve.error?.message ?? enqueue.error?.message ?? files.error?.message,
    selectedFile,
    metadata,
    files: files.data,
    page,
    setPage,
    valid: resolvedMagnet.current === magnet && Boolean(resolutionId),
  };
}
