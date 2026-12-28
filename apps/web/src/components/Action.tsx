import { useMutation, useQueryClient } from "@tanstack/react-query";

import { api } from "../lib/api";
import { DEFAULT_ACTION_ERROR, sanitizeTechnicalError } from "../lib/error-display";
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
      {m.error && (
        <div className="basis-full">
          <Alert tone="error">
            <p>{errorHint ?? DEFAULT_ACTION_ERROR}</p>
            <details className="mt-1">
              <summary className="cursor-pointer font-medium">Detalhes técnicos</summary>
              <p className="mt-1 break-words font-mono text-xs">
                {sanitizeTechnicalError(m.error.message)}
              </p>
            </details>
          </Alert>
        </div>
      )}
    </>
  );
}
