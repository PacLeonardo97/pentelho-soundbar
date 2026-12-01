import { type ZodType } from "zod";

import { autoChannelDefaults } from "../../../config/defaults/teamspeak.defaults.js";
import {
  legacyAutoKeys,
  legacyEnvironment,
  legacySettingsKeys,
  legacyValue,
} from "../../../config/legacy.js";
import {
  type ConnectionOverrides,
  connectionOverrides,
  connectionOverrideSchema,
  operational,
  operationalDefaults,
  operationalSchema,
} from "../../../config/operational.js";
import {
  type ApplicationSettings,
  autoChannelSchema,
  autoSettings,
  settings,
  settingsDefaults,
  settingsSchema,
} from "../../../config/settings.js";
import type { SettingsRepository } from "../repositories/settings-repository.js";

function validate<T>(schema: ZodType<T>, value: unknown, label: string): T {
  const result = schema.safeParse(value);
  if (!result.success) throw new Error(`Configuração inválida: ${label}`);

  return result.data;
}

function readJson(value: string, key: string): unknown {
  try {
    return JSON.parse(value);
  } catch {
    throw new Error(`Configuração persistida inválida: ${key}`);
  }
}

export class SettingsService {
  constructor(private readonly repository: SettingsRepository) {}
  initialize(source: Record<string, string | undefined> = legacyEnvironment) {
    const loaded = this.repository.transaction(() => {
      const entries = Object.entries(settingsDefaults).map(([key, fallback]) => {
        const persisted = this.repository.get("app." + key);
        const oldVolume = key === "musicVolume" ? this.repository.get("music_volume") : undefined;
        const legacy = source[legacySettingsKeys[key as keyof typeof legacySettingsKeys]];

        return [
          key,
          persisted !== undefined
            ? readJson(persisted, key)
            : oldVolume !== undefined
              ? Number(oldVolume)
              : legacy !== undefined
                ? legacyValue(legacy, fallback)
                : fallback,
        ];
      });
      const application = validate(settingsSchema, Object.fromEntries(entries), "application");

      for (const [key, value] of Object.entries(application))
        this.repository.insert("app." + key, value);

      const storedAuto = this.repository.get("auto_channel");
      const storedChannel = storedAuto
        ? (readJson(storedAuto, "auto_channel") as Record<string, unknown>)
        : {};
      const savedAutoDefaults = this.repository.get("configuration.autoDefaults");
      const auto = savedAutoDefaults
        ? validate(autoChannelSchema, readJson(savedAutoDefaults, "auto defaults"), "auto defaults")
        : { ...autoChannelDefaults };

      for (const [key, env] of Object.entries(legacyAutoKeys)) {
        if (!savedAutoDefaults && storedChannel[key] === undefined && source[env] !== undefined)
          Object.assign(auto, { [key]: legacyValue(source[env], auto[key as keyof typeof auto]) });
      }

      const channel = validate(autoChannelSchema, { ...auto, ...storedChannel }, "auto_channel");
      this.repository.insert("auto_channel", channel);
      this.repository.insert("configuration.autoDefaults", channel);

      const previous = this.repository.get("configuration.operational");
      const limits = { ...operationalDefaults };

      for (const key of Object.keys(limits) as Array<keyof typeof limits>)
        if (source[key] !== undefined) limits[key] = Number(source[key]);

      const defaults = validate(
        operationalSchema,
        previous ? readJson(previous, "operational") : limits,
        "operational defaults",
      );
      this.repository.insert("configuration.operational", defaults);
      this.repository.insert("configuration.version", 1);

      const savedConnection = this.repository.get("configuration.connection");
      const connection = savedConnection
        ? validate(connectionOverrideSchema, readJson(savedConnection, "connection"), "connection")
        : {};

      return { application, channel, defaults, connection };
    });
    Object.assign(settings, loaded.application);
    Object.assign(autoSettings, loaded.channel);
    Object.assign(operational, loaded.defaults);
    delete connectionOverrides.host;
    delete connectionOverrides.port;
    Object.assign(connectionOverrides, loaded.connection);

    return { ...loaded.application };
  }
  current(): ApplicationSettings {
    const values = Object.fromEntries(
      Object.entries(settingsDefaults).map(([key, fallback]) => {
        const value = this.repository.get("app." + key);

        return [key, value === undefined ? fallback : readJson(value, key)];
      }),
    );

    return validate(settingsSchema, values, "application");
  }
  update(input: Partial<ApplicationSettings>) {
    const next = validate(settingsSchema, { ...this.current(), ...input }, "application");
    this.repository.transaction(() => {
      for (const [key, value] of Object.entries(input)) this.repository.set("app." + key, value);
    });
    Object.assign(settings, next);

    return { ...settings };
  }
  updateOperational(input: Partial<typeof operational>) {
    const stored = this.repository.get("configuration.operational");
    const base = stored
      ? validate(operationalSchema, readJson(stored, "operational"), "operational")
      : { ...operational };
    const next = validate(operationalSchema, { ...base, ...input }, "operational");
    this.repository.set("configuration.operational", next);
    Object.assign(operational, next);

    return { ...operational };
  }
  updateConnection(input: ConnectionOverrides) {
    const stored = this.repository.get("configuration.connection");
    const base = stored
      ? validate(connectionOverrideSchema, readJson(stored, "connection"), "connection")
      : {};
    const next = validate(connectionOverrideSchema, { ...base, ...input }, "connection");
    this.repository.set("configuration.connection", next);
    delete connectionOverrides.host;
    delete connectionOverrides.port;
    Object.assign(connectionOverrides, next);

    return { ...connectionOverrides };
  }
  auto(input: unknown) {
    const next = validate(autoChannelSchema, input, "auto_channel");
    this.repository.set("auto_channel", next);
    Object.assign(autoSettings, next);

    return next;
  }
}
