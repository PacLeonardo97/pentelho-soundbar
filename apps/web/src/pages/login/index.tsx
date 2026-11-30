import { useMutation } from "@tanstack/react-query";
import { z } from "zod";

import { Alert, Button, Panel } from "../../components/ui";
import { field } from "../../components/ui-styles";
import { useAppForm } from "../../forms/form";
import { api } from "../../lib/api";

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
          className="mt-6 grid gap-3"
          onSubmit={(event) => {
            event.preventDefault();
            void form.handleSubmit();
          }}
        >
          <form.AppField name="username">
            {(input) => (
              <input.TextInput className={field} placeholder="Usuário" aria-label="Usuário" />
            )}
          </form.AppField>
          <form.AppField name="password">
            {(input) => (
              <input.TextInput
                className={field}
                type="password"
                placeholder="Senha"
                aria-label="Senha"
              />
            )}
          </form.AppField>
          <Button className="mt-1">Entrar</Button>
        </form>
        {error && (
          <div className="mt-4">
            <Alert>{error}</Alert>
          </div>
        )}
      </Panel>
    </div>
  );
}
