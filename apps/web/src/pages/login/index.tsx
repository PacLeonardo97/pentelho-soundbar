import { useState } from "react";

import { Alert, Button, Panel } from "../../components/ui";
import { field } from "../../components/ui-styles";
import { api } from "../../lib/api";

export function Login({ done }: { done: () => void }) {
  const [username, setU] = useState("admin"),
    [password, setP] = useState(""),
    [error, setE] = useState("");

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
          onSubmit={async (e) => {
            e.preventDefault();
            try {
              await api("/auth/login", "POST", { username, password });
              done();
            } catch (x) {
              setE(String(x));
            }
          }}
        >
          <input
            className={field}
            value={username}
            onChange={(e) => setU(e.target.value)}
            placeholder="Usuário"
            aria-label="Usuário"
          />
          <input
            className={field}
            type="password"
            value={password}
            onChange={(e) => setP(e.target.value)}
            placeholder="Senha"
            aria-label="Senha"
          />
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
