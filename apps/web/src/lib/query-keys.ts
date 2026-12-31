export const queryKeys = {
  resource: (path: string) => {
    const [base, query] = path.split("?");

    const parameters = new URLSearchParams(query);
    parameters.sort();

    return query === undefined ? [base] : [base, parameters.toString()];
  },
  musicSearch: (query: string, provider: string) => ["/music/search", query, provider],
  playlist: (id: string) => [`/music/playlists/${id}`],
  videoLibrary: (page: number) => ["/videos", page],
  videoHistory: (page: number, target?: string) =>
    target ? ["/videos/history", page, target] : ["/videos/history", page],
  videoSearch: (q: string, provider: string, page: number) => ["/videos/search", q, provider, page],
  nowPlaying: ["/now-playing"] as const,
};
export function affectedResources(path: string) {
  if (path.startsWith("/bot/"))
    return [
      "/overview",
      "/bot/status",
      "/teamspeak/channels",
      "/teamspeak/users",
      "/auto-channel/status",
    ];
  if (path.startsWith("/discord/")) return ["/discord/status"];
  if (path.startsWith("/commands"))
    return [
      "/commands",
      "/overview",
      ...(path.endsWith("/execute") ? ["/playback/status", "/queue", "/history"] : []),
    ];
  if (path.startsWith("/sounds")) return ["/sounds", "/overview"];
  if (path.startsWith("/playback"))
    return ["/overview", "/playback/status", "/queue", "/videos/player", "/history"];

  return [path.split("?")[0]];
}
