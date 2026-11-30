import { keepPreviousData, queryOptions } from "@tanstack/react-query";

import { api } from "./api";
import { queryKeys } from "./query-keys";

export function resourceOptions<T>(path: string) {
  return queryOptions({
    queryKey: queryKeys.resource(path),
    queryFn: ({ signal }) => api<T>(path, "GET", undefined, { signal }),
    staleTime: 15_000,
    placeholderData: keepPreviousData,
  });
}
