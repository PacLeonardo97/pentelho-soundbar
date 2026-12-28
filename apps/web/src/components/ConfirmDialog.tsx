import { AlertTriangle, LoaderCircle, Trash2, X } from "lucide-react";
import { type ReactNode, useEffect, useId, useRef } from "react";

import { cx } from "../lib/class-names";
import { Button } from "./ui/Button";

export type ConfirmDialogProps = {
  open: boolean;
  title: string;
  description?: ReactNode;
  confirmLabel?: string;
  cancelLabel?: string;
  variant?: "default" | "danger";
  pending?: boolean;
  error?: string | null;
  onConfirm: () => void;
  onCancel: () => void;
};

export function ConfirmDialog({
  open,
  title,
  description,
  confirmLabel = "Confirmar",
  cancelLabel = "Cancelar",
  variant = "default",
  pending = false,
  error,
  onConfirm,
  onCancel,
}: ConfirmDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);

  const titleId = useId();
  const descriptionId = useId();

  const isDanger = variant === "danger";
  const Icon = isDanger ? Trash2 : AlertTriangle;

  useEffect(() => {
    const dialog = dialogRef.current;

    if (!dialog) return;

    if (open && !dialog.open) {
      dialog.showModal();
      cancelRef.current?.focus();
    } else if (!open && dialog.open) {
      dialog.close();
    }
  }, [open]);

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby={titleId}
      aria-describedby={description ? descriptionId : undefined}
      aria-busy={pending}
      onCancel={(event) => {
        event.preventDefault();

        if (!pending) {
          onCancel();
        }
      }}
      className={cx(
        "fixed inset-0 m-auto",
        "w-[calc(100%-2rem)] max-w-md",
        "max-h-[calc(100dvh-2rem)] overflow-y-auto",
        "rounded-xl border border-[#334155]",
        "bg-[#151d2b] p-0 text-slate-100",
        "shadow-2xl",
        "backdrop:bg-black/65 backdrop:backdrop-blur-sm",
      )}
    >
      <div className="grid gap-5 p-5">
        {/* Header */}
        <div className="flex items-start gap-3">
          <div
            className={cx(
              "flex size-11 shrink-0 items-center justify-center rounded-lg",
              isDanger ? "bg-rose-500/10 text-rose-400" : "bg-amber-500/10 text-amber-400",
            )}
          >
            <Icon size={21} />
          </div>

          <div className="min-w-0 flex-1">
            <h2 id={titleId} className="text-base font-semibold text-slate-100">
              {title}
            </h2>

            {isDanger && (
              <p className="mt-1 text-xs text-slate-400">Esta ação não poderá ser desfeita.</p>
            )}
          </div>

          <Button
            type="button"
            variant="subtle"
            icon
            disabled={pending}
            aria-label="Fechar confirmação"
            className="size-8 border-transparent"
            onClick={onCancel}
          >
            <X size={17} />
          </Button>
        </div>

        {/* Description */}
        {description && (
          <div id={descriptionId} className="text-sm leading-relaxed text-slate-300">
            {description}
          </div>
        )}

        {/* Error */}
        {error && (
          <div
            role="alert"
            className="rounded-lg border border-rose-800/60 bg-rose-950/30 p-3 text-sm text-rose-300"
          >
            {error}
          </div>
        )}

        {/* Actions */}
        <div className="flex flex-wrap justify-end gap-2 border-t border-[#2c3749] pt-4">
          <Button
            ref={cancelRef}
            type="button"
            variant="secondary"
            disabled={pending}
            onClick={onCancel}
          >
            {cancelLabel}
          </Button>

          <Button
            type="button"
            variant={isDanger ? "danger" : "primary"}
            disabled={pending}
            onClick={onConfirm}
          >
            {pending ? (
              <LoaderCircle size={16} className="motion-safe:animate-spin" />
            ) : (
              <Icon size={16} />
            )}

            {pending ? "Processando…" : confirmLabel}
          </Button>
        </div>
      </div>
    </dialog>
  );
}
