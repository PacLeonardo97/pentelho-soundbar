import type { FastifyRequest } from "fastify";

import type { ApplicationContext } from "../../shared/application-context.js";
type WebSocket = { readyState: number; send: (data: string) => void };
export function registerWebSocket({
  app,
  auth,
  wsClients,
  ts,
  autoChannel,
}: Pick<ApplicationContext, "app" | "ts" | "autoChannel"> & {
  auth: (req: FastifyRequest) => unknown;
  wsClients: Set<WebSocket>;
}) {
  app.get("/ws", { websocket: true }, (socket, req) => {
    try {
      auth(req);
    } catch {
      socket.close(1008, "unauthorized");

      return;
    }

    wsClients.add(socket);
    socket.send(
      JSON.stringify({
        type: "bot.status",
        payload: ts.status,
        at: new Date().toISOString(),
      }),
    );
    socket.send(
      JSON.stringify({
        type: "auto_channel.status",
        payload: autoChannel.status(),
        at: new Date().toISOString(),
      }),
    );
    socket.on("close", () => wsClients.delete(socket));
  });
}
