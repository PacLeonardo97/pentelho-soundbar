export function mayUseMock(debug: boolean, status?: number) {
  return debug && (status === undefined || status >= 500 || status < 400);
}

export function mayMockRequest(path: string, method: string) {
  return (
    method === "GET" ||
    path === "/auth/login" ||
    path === "/auth/logout" ||
    path.startsWith("/voice-triggers")
  );
}
