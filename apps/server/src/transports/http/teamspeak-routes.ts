import { z } from "zod";

import { validate } from "../../shared/application.js";
import type { ApplicationContext } from "../../shared/application-context.js";
export function registerTeamspeakRoutes({
  app,
  env,
  ts,
  playback,
  autoChannel,
}: ApplicationContext) {
  app.get("/api/bot/status", async () => ({
    ...ts.status,
    uptimeSeconds: process.uptime(),
  }));
  app.post("/api/bot/connect", async () => {
    await ts.connect();
    playback.resumeAfterIdle(true);
    autoChannel.manualConnect();

    return ts.status;
  });
  app.post("/api/bot/disconnect", async () => {
    autoChannel.manualDisconnect();
    playback.suspendForIdle();
    await ts.disconnect();

    return ts.status;
  });
  app.post("/api/bot/reconnect", async () => {
    await ts.reconnect();
    playback.resumeAfterIdle(true);
    autoChannel.manualConnect();

    return ts.status;
  });
  app.post("/api/bot/join", async (req) => {
    const b = validate(z.object({ channelId: z.string().regex(/^\d+$/) }), req.body);
    await ts.join(b.channelId);

    return ts.status;
  });
  app.post("/api/bot/leave", async () => {
    const home = ts.channels().find((c) => c.name === env.channel);
    if (!home)
      throw Object.assign(new Error("Canal padrão indisponível"), {
        statusCode: 409,
      });
    await ts.join(home.id);

    return ts.status;
  });
  app.get("/api/teamspeak/channels", async () => ts.channels());
  app.get("/api/teamspeak/users", async () => ts.users());
}
