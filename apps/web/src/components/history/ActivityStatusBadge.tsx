import { StatusBadge, type StatusBadgeProps, type StatusBadgeTone } from "../StatusBadge";

const statusLabel: Record<string, string> = {
  queued: "Na fila",
  playing: "Tocando",
  completed: "Concluído",
  simulated: "Simulado",
  ignored: "Ignorado",
  error: "Falhou",
  cancelled: "Cancelado",
  interrupted: "Interrompido",
  stopped: "Parado",
};

const statusTone: Partial<Record<string, StatusBadgeTone>> = {
  completed: "success",
  simulated: "info",
  ignored: "warning",
  playing: "info",
  error: "danger",
};

type ActivityStatusBadgeProps = Omit<StatusBadgeProps, "children" | "tone"> & {
  status: string;
};

export function ActivityStatusBadge({ status, ...rest }: ActivityStatusBadgeProps) {
  return (
    <StatusBadge {...rest} tone={statusTone[status] ?? "neutral"}>
      {statusLabel[status] ?? status}
    </StatusBadge>
  );
}
