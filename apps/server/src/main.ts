import { createApp } from "./app.js";
import { SERVER_PORT } from "./config/constants/server.constants.js";
import { env, ts } from "./core.js";

const { app, autoChannel } = await createApp();
autoChannel.start();
if (env.host && !autoChannel.settings.enabled) void ts.connect().catch((e) => app.log.error(e));
await app.listen({
  port: SERVER_PORT,
  host: "0.0.0.0",
});

for (const signal of ["SIGTERM", "SIGINT"] as const)
  process.once(signal, () => {
    void app.close().catch((error) => {
      app.log.error(error);
      process.exitCode = 1;
    });
  });
