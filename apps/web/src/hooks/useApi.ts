import { useQuery } from "@tanstack/react-query";

import { resourceOptions } from "../lib/query-options";

export function useApi<T, S = T>(path: string, select?: (value: T) => S) {
  return useQuery({ ...resourceOptions<T>(path), select });
}
