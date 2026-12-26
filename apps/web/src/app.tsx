import { useQuery, useQueryClient } from "@tanstack/react-query";
import { BrowserRouter } from "react-router-dom";

import { AppLayout } from "./components/AppLayout";
import { api } from "./lib/api";
import { DiscordActivityPage } from "./pages/activity";
import { Login } from "./pages/login";

export default function App() {
  const isActivityRoute =
    typeof window !== "undefined" && window.location.pathname.startsWith("/activity");
  const client = useQueryClient();
  const session = useQuery({
    queryKey: ["/auth/me"],
    queryFn: ({ signal }) => api("/auth/me", "GET", undefined, { signal }),
    enabled: !isActivityRoute,
    retry: false,
    staleTime: Infinity,
  });

  if (isActivityRoute) {
    return <DiscordActivityPage />;
  }

  if (session.isPending) return null;
  if (!session.isSuccess)
    return <Login done={() => void client.invalidateQueries({ queryKey: ["/auth/me"] })} />;

  return (
    <BrowserRouter>
      <AppLayout />
    </BrowserRouter>
  );
}
