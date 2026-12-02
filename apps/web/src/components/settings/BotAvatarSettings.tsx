import { useMutation } from "@tanstack/react-query";
import { RotateCcw, Upload } from "lucide-react";
import { useRef, useState } from "react";

import { api } from "../../lib/api";
import { Alert, Button, Panel, SectionHeading } from "../ui";

const MAX_AVATAR_BYTES = 200_000;
const ACCEPTED_TYPES = "image/png,image/jpeg,image/webp,image/gif";

type BotAvatarResponse = {
  md5: string;
  bytes: number;
  custom: boolean;
  synced: boolean;
  mode?: string;
  warning?: string;
};

export function BotAvatarSettings() {
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [version, setVersion] = useState(0);
  const [clientError, setClientError] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<{ tone: "success" | "error"; text: string } | null>(
    null,
  );

  const upload = useMutation({
    mutationFn: (file: File) => {
      const formData = new FormData();
      formData.append("avatar", file);

      return api<BotAvatarResponse>("/bot/avatar", "POST", formData);
    },
    onSuccess: (res) => {
      setClientError(null);
      setVersion((v) => v + 1);
      if (res.warning) {
        setFeedback({
          tone: "error",
          text: `Avatar salvo, mas houve aviso ao sincronizar no TeamSpeak: ${res.warning}`,
        });
      } else {
        setFeedback({
          tone: "success",
          text: res.synced
            ? "Avatar atualizado e sincronizado no TeamSpeak."
            : "Avatar salvo. Será aplicado automaticamente ao conectar no TeamSpeak.",
        });
      }
    },
    onError: (err: Error) => {
      setFeedback({ tone: "error", text: err.message });
    },
  });

  const reset = useMutation({
    mutationFn: () => api<BotAvatarResponse>("/bot/avatar", "DELETE"),
    onSuccess: (res) => {
      setClientError(null);
      setVersion((v) => v + 1);
      setFeedback({
        tone: "success",
        text: res.synced
          ? "Avatar padrão restaurado e sincronizado no TeamSpeak."
          : "Avatar padrão restaurado.",
      });
    },
    onError: (err: Error) => {
      setFeedback({ tone: "error", text: err.message });
    },
  });

  const busy = upload.isPending || reset.isPending;

  function handleFileChange(event: React.ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;

    if (file.size > MAX_AVATAR_BYTES) {
      setClientError("A imagem excede o limite de 200 KB permitido pelo TeamSpeak.");
      setFeedback(null);

      return;
    }

    setClientError(null);
    setFeedback(null);
    upload.mutate(file);
  }

  return (
    <Panel aria-labelledby="bot-avatar-title">
      <SectionHeading
        id="bot-avatar-title"
        title="Avatar do bot"
        description="Imagem exibida no perfil do bot no TeamSpeak (PNG, JPEG, WEBP ou GIF até 200 KB)."
      />
      <div className="flex flex-wrap items-center gap-4">
        <div className="size-16 shrink-0 overflow-hidden rounded-xl border border-[#2c3749] bg-[#111a29]">
          <img
            src={`/api/bot/avatar?v=${version}`}
            alt="Avatar atual do bot no TeamSpeak"
            width={64}
            height={64}
            className="size-full object-cover"
          />
        </div>
        <div className="flex flex-wrap items-center gap-2.5">
          <input
            ref={fileInputRef}
            type="file"
            accept={ACCEPTED_TYPES}
            onChange={handleFileChange}
            className="hidden"
            aria-label="Selecionar nova imagem de avatar do bot"
          />
          <Button type="button" disabled={busy} onClick={() => fileInputRef.current?.click()}>
            <Upload size={15} />
            {upload.isPending ? "Enviando…" : "Alterar avatar"}
          </Button>
          <Button
            type="button"
            variant="subtle"
            disabled={busy}
            onClick={() => {
              setClientError(null);
              setFeedback(null);
              reset.mutate();
            }}
          >
            <RotateCcw size={15} />
            {reset.isPending ? "Restaurando…" : "Restaurar padrão"}
          </Button>
        </div>
      </div>
      {clientError && (
        <div className="mt-3">
          <Alert>{clientError}</Alert>
        </div>
      )}
      {feedback && (
        <div className="mt-3">
          <Alert tone={feedback.tone}>{feedback.text}</Alert>
        </div>
      )}
    </Panel>
  );
}
