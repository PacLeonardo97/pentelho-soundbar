import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Copy, Pencil, Plus, Trash2 } from "lucide-react";
import { useState } from "react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { voiceActionLabels } from "../../features/voice-triggers/model";
import { useApi } from "../../hooks/useApi";
import type { VoiceTrigger } from "../../types/voiceTriggers";
import {
  Alert,
  Button,
  ConfirmDialog,
  CountBadge,
  Empty,
  Panel,
  SectionHeading,
  StatusBadge,
  Switch,
} from "../ui";

export function VoiceTriggerList({
  onCreate,
  onEdit,
}: {
  onCreate: () => void;
  onEdit: (trigger: VoiceTrigger) => void;
}) {
  const [triggerToDelete, setTriggerToDelete] = useState<VoiceTrigger | null>(null);

  const client = useQueryClient();
  const { data: triggers, error } = useApi<VoiceTrigger[]>("/voice-triggers");
  const refresh = () => client.invalidateQueries({ queryKey: ["/voice-triggers"], exact: true });
  const change = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) =>
      voiceTriggerApi.setEnabled(id, enabled),
    onSuccess: refresh,
  });
  const duplicate = useMutation({ mutationFn: voiceTriggerApi.duplicate, onSuccess: refresh });
  const remove = useMutation({ mutationFn: voiceTriggerApi.remove, onSuccess: refresh });
  const mutationError = change.error ?? duplicate.error;

  const sortedTriggers =
    triggers && Array.isArray([...triggers])
      ? [...triggers].sort((a, b) => {
          if (a.enabled !== b.enabled) {
            return a.enabled ? -1 : 1;
          }

          return a.name.localeCompare(b.name, "pt-BR", {
            sensitivity: "base",
          });
        })
      : [];

  return (
    <Panel aria-labelledby="voice-trigger-list-title">
      <SectionHeading
        id="voice-trigger-list-title"
        title="Comandos de voz cadastrados"
        description="Frases reconhecidas pelo bot e suas respectivas ações."
      >
        <div className="flex items-center gap-3">
          {triggers && <CountBadge value={triggers.length} />}
          <Button onClick={onCreate}>
            <Plus size={17} /> Novo comando
          </Button>
        </div>
      </SectionHeading>
      {mutationError && (
        <div className="mb-4">
          <Alert>{mutationError.message}</Alert>
        </div>
      )}
      {error && !triggers ? (
        <Empty>
          Não foi possível carregar os comandos de voz. Recarregue a página. Detalhes:{" "}
          {error.message}
        </Empty>
      ) : !triggers ? (
        <p className="text-sm text-slate-400">Carregando comandos de voz…</p>
      ) : triggers.length === 0 ? (
        <Empty>Crie um comando de voz e escolha o que o bot fará quando reconhecer a frase.</Empty>
      ) : (
        <ul className="grid gap-3">
          {sortedTriggers.map((trigger) => (
            <li
              key={trigger.id}
              className="rounded-xl border border-[#2c3749] bg-[#111a29] p-4 sm:p-5"
            >
              <div className="flex flex-col gap-4 sm:flex-row sm:items-start">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <h3 className="font-semibold text-slate-100">{trigger.name}</h3>
                    <span className="rounded-full border border-slate-600 px-2 py-0.5 text-xs text-slate-300">
                      {trigger.matchType === "exact"
                        ? "Exata"
                        : trigger.matchType === "contains"
                          ? "Contém"
                          : "Com parâmetros"}
                    </span>
                    {!trigger.enabled && <StatusBadge tone="neutral">Desativado</StatusBadge>}
                  </div>
                  {trigger.description && (
                    <p className="mt-1 text-sm leading-relaxed text-slate-400">
                      {trigger.description}
                    </p>
                  )}
                  <ul
                    className="mt-3 flex flex-wrap gap-2"
                    aria-label={`Frases de ${trigger.name}`}
                  >
                    {trigger.phrases.map((phrase) => (
                      <li
                        key={phrase}
                        className="rounded-md bg-[#22314c] px-2.5 py-1 text-xs text-blue-100"
                      >
                        {phrase}
                      </li>
                    ))}
                  </ul>
                  <p className="mt-3 text-xs leading-relaxed text-slate-400">
                    {voiceActionLabels[trigger.action]} · prioridade {trigger.priority} · intervalo{" "}
                    {trigger.cooldownSeconds}s · confiança mínima{" "}
                    {Math.round(trigger.minConfidence * 100)}%
                  </p>
                  <p className="mt-1 text-xs text-slate-400">
                    Permissões:{" "}
                    {trigger.permissions.length ? trigger.permissions.join(", ") : "todos"}
                  </p>
                </div>
                <div className="flex shrink-0 flex-wrap items-center gap-2">
                  <Switch
                    checked={trigger.enabled}
                    disabled={change.isPending}
                    aria-label={`${trigger.enabled ? "Desativar" : "Ativar"} ${trigger.name}`}
                    onChange={(enabled) => change.mutate({ id: trigger.id, enabled })}
                  />
                  <Button
                    variant="subtle"
                    icon
                    aria-label={`Editar ${trigger.name}`}
                    onClick={() => onEdit(trigger)}
                  >
                    <Pencil size={17} />
                  </Button>
                  <Button
                    variant="subtle"
                    icon
                    aria-label={`Duplicar ${trigger.name}`}
                    disabled={duplicate.isPending}
                    onClick={() => duplicate.mutate(trigger.id)}
                  >
                    <Copy size={17} />
                  </Button>
                  <Button
                    variant="danger"
                    icon
                    aria-label={`Excluir ${trigger.name}`}
                    disabled={remove.isPending}
                    onClick={() => {
                      remove.reset();
                      setTriggerToDelete(trigger);
                    }}
                  >
                    <Trash2 size={17} />
                  </Button>
                </div>
              </div>
            </li>
          ))}
        </ul>
      )}

      <ConfirmDialog
        open={triggerToDelete !== null}
        title="Excluir comando de voz?"
        description={
          <>
            O comando <strong className="text-slate-100">{triggerToDelete?.name}</strong> será
            removido permanentemente.
          </>
        }
        variant="danger"
        confirmLabel="Excluir comando"
        pending={remove.isPending}
        error={remove.error?.message}
        onCancel={() => {
          setTriggerToDelete(null);
          remove.reset();
        }}
        onConfirm={() => {
          if (!triggerToDelete) return;

          remove.mutate(triggerToDelete.id, {
            onSuccess: () => {
              setTriggerToDelete(null);
            },
          });
        }}
      />
    </Panel>
  );
}
