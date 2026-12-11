/** Development mocks must never be enabled in production. */
export function isDebugMode(value: unknown, development: boolean) {
  return development && String(value).trim().toLowerCase() === "true";
}

export function mayUseMock(debug: boolean, status?: number) {
  return debug && (status === undefined || status >= 500 || status < 400);
}

export function mayMockRequest(_path: string, method: string) {
  return ["GET", "POST", "PATCH", "PUT", "DELETE", "HEAD", "OPTIONS"].includes(
    method.toUpperCase(),
  );
}
