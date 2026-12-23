import { useMutation, useQueryClient } from "@tanstack/react-query";

import { api } from "../lib/api";
import { affectedResources } from "../lib/query-keys";
import { Alert, Button } from "./ui";

export function Action({
  label,
  path,
  body,
  method = "POST",
  variant = "primary",
  errorHint,
}: {
  label: string;
  path: string;
  body?: unknown;
  method?: string;
  errorHint?: string;
  variant?: "primary" | "secondary" | "subtle" | "danger";
}) {
  const qc = useQueryClient();
  const m = useMutation({
    mutationFn: () => api(path, method, body),
    onSuccess: () =>
      Promise.all(
        affectedResources(path).map((key) =>
          qc.invalidateQueries({ queryKey: [key], refetchType: "active" }),
        ),
      ),
  });

  return (
    <>
      <Button variant={variant} onClick={() => m.mutate()} disabled={m.isPending}>
        {label}
      </Button>
      {errorHint && m.error && (
        <div className="basis-full">
          <Alert tone="error">
            {errorHint}
            <details>
              <summary>Detalhes técnicos</summary>
              {m.error.message}
            </details>
          </Alert>
        </div>
      )}
    </>
  );
}
