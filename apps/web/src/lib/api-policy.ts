export function mayUseMock(debug: boolean, status?: number) {
  return debug && (status === undefined || status >= 500 || status < 400);
}
