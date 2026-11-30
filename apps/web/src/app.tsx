import { useEffect, useState } from "react";
import { BrowserRouter } from "react-router-dom";

import { Shell } from "./components/Shell";
import { api } from "./lib/api";
import { Login } from "./pages/login";

export default function App() {
  const [ready, setReady] = useState(false);
  const [logged, setLogged] = useState(false);

  useEffect(() => {
    api("/auth/me")
      .then(() => setLogged(true))
      .catch(() => {})
      .finally(() => setReady(true));
  }, []);

  if (!ready) return null;
  if (!logged) return <Login done={() => setLogged(true)} />;

  return (
    <BrowserRouter>
      <Shell />
    </BrowserRouter>
  );
}
