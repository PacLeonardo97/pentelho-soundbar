import { expect, type Page } from "@playwright/test";

export const E2E_ADMIN = {
  username: process.env.E2E_ADMIN_USERNAME ?? "e2e_admin",
  password: process.env.E2E_ADMIN_PASSWORD ?? "e2e_admin_password_123",
};

export const E2E_VIEWER = {
  username: process.env.E2E_VIEWER_USERNAME ?? "e2e_viewer",
  password: process.env.E2E_VIEWER_PASSWORD ?? "e2e_viewer_password_123",
};

export const E2E_CONTROL_URL = `http://127.0.0.1:${process.env.E2E_CONTROL_PORT ?? 3040}`;

export async function loginViaUi(page: Page, username: string, password: string) {
  await page.goto("/");

  const loginHeading = page.getByRole("heading", { name: /SoundBot|Entrar|Login/i }).first();
  await expect(loginHeading).toBeVisible();

  await page.getByLabel(/Usuário/i).fill(username);
  await page.getByLabel(/Senha/i).fill(password);
  await page.getByRole("button", { name: /Entrar/i }).click();

  await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();
}

export async function loginViaApi(page: Page, username: string, password: string) {
  const res = await page.request.post("/api/auth/login", {
    data: { username, password },
  });
  expect(res.ok(), `login failed for ${username}: HTTP ${res.status()}`).toBe(true);
}

export async function loginAsAdmin(page: Page) {
  await loginViaApi(page, E2E_ADMIN.username, E2E_ADMIN.password);
}

export async function loginAsViewer(page: Page) {
  await loginViaApi(page, E2E_VIEWER.username, E2E_VIEWER.password);
}

export async function getBackendInfo(): Promise<{
  backendPort: number;
  dataDir: string;
  dbPath: string;
}> {
  const res = await fetch(`${E2E_CONTROL_URL}/info`);
  expect(res.ok).toBe(true);

  return (await res.json()) as { backendPort: number; dataDir: string; dbPath: string };
}

export async function restartRealBackend(): Promise<void> {
  const res = await fetch(`${E2E_CONTROL_URL}/restart`, { method: "POST" });
  expect(res.ok, `backend restart failed: HTTP ${res.status}`).toBe(true);
}
