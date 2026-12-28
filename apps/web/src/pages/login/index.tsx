import { useMutation } from "@tanstack/react-query";
import { z } from "zod";

import { Alert, Button, Panel } from "../../components/ui";
import { useAppForm } from "../../forms/form";
import { api } from "../../lib/api";
import { sanitizeTechnicalError } from "../../lib/error-display";

export function Login({ done }: { done: () => void }) {
  const mutation = useMutation({
    mutationFn: (value: { username: string; password: string }) =>
      api("/auth/login", "POST", value),
    onSuccess: done,
  });
  const form = useAppForm({
    defaultValues: { username: "admin", password: "" },
    validators: { onSubmit: z.object({ username: z.string(), password: z.string() }) },
    onSubmit: async ({ value }) => {
      try {
        await mutation.mutateAsync(value);
      } catch {
        /* The mutation exposes the backend error below. */
      }
    },
  });
  const error = mutation.error?.message;

  return (
    <div className="grid min-h-screen place-items-center px-4">
      <Panel className="w-full max-w-sm">
        <h1>
          <img
            src="/assets/logo/logo-horizontal.png.png"
            alt="SoundBot"
            width={1200}
            height={223}
            className="h-auto w-full"
          />
        </h1>
        <p className="mt-4 text-slate-400">Entrar no painel</p>
        <form
          className="mt-6 grid gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            void form.handleSubmit();
          }}
        >
          <form.AppField name="username">
            {(input) => (
              <input.TextInput id="login-username" label="Usuário" autoComplete="username" />
            )}
          </form.AppField>
          <form.AppField name="password">
            {(input) => (
              <input.TextInput
                id="login-password"
                label="Senha"
                type="password"
                autoComplete="current-password"
              />
            )}
          </form.AppField>
          <Button className="mt-1">Entrar</Button>
        </form>
        {error && (
          <div className="mt-4">
            <Alert>
              Não foi possível entrar no painel. Confira usuário e senha e tente novamente.
              <details className="mt-1">
                <summary className="cursor-pointer font-medium">Detalhes técnicos</summary>
                <p className="mt-1 break-words font-mono text-xs">
                  {sanitizeTechnicalError(error)}
                </p>
              </details>
            </Alert>
          </div>
        )}
      </Panel>
    </div>
  );
}
