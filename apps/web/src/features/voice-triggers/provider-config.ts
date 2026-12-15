import { z } from "zod";

export const remoteProviderSchema = z
  .object({
    enabled: z.boolean(),
    endpointUrl: z.string(),
    apiKey: z.string(),
    clearApiKey: z.boolean(),
    region: z.string(),
    voiceId: z.string(),
    timeoutMs: z.number().int().min(1000).max(30000),
    awsAccessKeyId: z.string(),
    awsSecretAccessKey: z.string(),
    awsSessionToken: z.string(),
  })
  .superRefine((value, context) => {
    if (value.enabled && !value.endpointUrl.startsWith("https://")) {
      context.addIssue({
        code: "custom",
        path: ["endpointUrl"],
        message: "Informe um endpoint HTTPS.",
      });
    }

    if (
      (value.awsAccessKeyId || value.awsSecretAccessKey || value.awsSessionToken) &&
      (!value.awsAccessKeyId.trim() || !value.awsSecretAccessKey.trim())
    ) {
      context.addIssue({
        code: "custom",
        path: ["awsSecretAccessKey"],
        message: "Informe Access Key ID e Secret Access Key juntos.",
      });
    }
  });

export type RemoteProviderValues = z.infer<typeof remoteProviderSchema>;

export function remoteProviderPayload(value: RemoteProviderValues, isPolly: boolean) {
  const apiKey = isPolly
    ? value.awsAccessKeyId.trim() && value.awsSecretAccessKey.trim()
      ? JSON.stringify({
          accessKeyId: value.awsAccessKeyId.trim(),
          secretAccessKey: value.awsSecretAccessKey.trim(),
          sessionToken: value.awsSessionToken.trim() || undefined,
        })
      : undefined
    : value.apiKey.trim() || undefined;

  return {
    enabled: value.enabled,
    endpointUrl: value.endpointUrl.trim(),
    apiKey,
    clearApiKey: value.clearApiKey && !apiKey,
    region: value.region.trim() || undefined,
    voiceId: value.voiceId.trim() || undefined,
    timeoutMs: value.timeoutMs,
  };
}
