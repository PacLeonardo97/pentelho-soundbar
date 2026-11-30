import { useQuery } from "@tanstack/react-query";

import { api } from "../lib/api";
export function useApi<T>(key: string) {
  return useQuery({
    queryKey: key.includes("?") ? [key.split("?")[0], key.split("?")[1]] : [key],
    queryFn: () => api<T>(key),
  });
}
