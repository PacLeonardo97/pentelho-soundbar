import { keepPreviousData, useQuery } from "@tanstack/react-query";

import { api } from "../lib/api";
import { queryKeys } from "../lib/query-keys";
export function useApi<T, S = T>(key: string, select?: (value: T) => S) {
  return useQuery({
    queryKey: queryKeys.resource(key),
    queryFn: ({ signal }) => api<T>(key, "GET", undefined, { signal }),
    select,
    staleTime: 15000,
    placeholderData: keepPreviousData,
  });
}
