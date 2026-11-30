import { useMutation, useQueryClient } from "@tanstack/react-query";

import { api } from "../lib/api";
import { affectedResources } from "../lib/query-keys";

/** HTTP writes share the API client and refresh only their affected resources. */
export function useResourceMutation() {
  const client = useQueryClient();

  return useMutation({
    mutationFn: ({ path, method, body }: { path: string; method: string; body?: unknown }) =>
      api(path, method, body),
    onSuccess: (_result, { path }) =>
      Promise.all(
        affectedResources(path).map((key) => client.invalidateQueries({ queryKey: [key] })),
      ),
  });
}
