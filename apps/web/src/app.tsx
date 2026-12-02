import { useQuery, useQueryClient } from "@tanstack/react-query";
import { BrowserRouter } from "react-router-dom";

import { Shell } from "./components/Shell";
import { api } from "./lib/api";
import { Login } from "./pages/login";

console.log("teste owner");

export default function App() {
  const client = useQueryClient();
  const session = useQuery({
    queryKey: ["/auth/me"],
    queryFn: ({ signal }) => api("/auth/me", "GET", undefined, { signal }),
    retry: false,
    staleTime: Infinity,
  });
  if (session.isPending) return null;
  if (!session.isSuccess)
    return <Login done={() => void client.invalidateQueries({ queryKey: ["/auth/me"] })} />;

  return (
    <BrowserRouter>
      <Shell />
    </BrowserRouter>
  );
}
