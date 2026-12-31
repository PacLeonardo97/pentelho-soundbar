import {
  E2E_ADMIN,
  E2E_VIEWER,
  loginAsAdmin,
  loginAsViewer,
  loginViaUi,
} from "../fixtures/auth-helpers";
import { expect, test } from "../fixtures/runtime-guard";

test.describe("Real E2E — Authentication, RBAC, Navigation, and Dashboard Overview", () => {
  test("rejects invalid login, authenticates valid admin, persists session, and logs out cleanly", async ({
    page,
    guard,
  }) => {
    guard.expectHttpError({ url: "/api/auth/me", status: 401 });
    guard.expectHttpError({ url: "/api/auth/login", status: 401 });

    await page.goto("/");
    await page.getByLabel(/Usuário/i).fill(E2E_ADMIN.username);
    await page.getByLabel(/Senha/i).fill("wrong-password-123");
    await page.getByRole("button", { name: /Entrar/i }).click();

    await expect(page.getByRole("alert")).toContainText(
      /Não foi possível entrar no painel|Credenciais inválidas/i,
    );

    await page.getByLabel(/Senha/i).fill(E2E_ADMIN.password);
    await page.getByRole("button", { name: /Entrar/i }).click();
    await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();

    // Session persists across hard reload
    await page.reload();
    await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();

    // Logout clears session
    const logoutBtn = page.getByRole("button", { name: "Sair" });
    await logoutBtn.click();
    await expect(page.getByLabel(/Usuário/i)).toBeVisible();

    // Direct API check confirms session cookie is invalidated on both auth and domain endpoints
    const meAfterLogout = await page.request.get("/api/auth/me");
    expect(meAfterLogout.status()).toBe(401);

    const overviewAfterLogout = await page.request.get("/api/overview");
    expect(overviewAfterLogout.status()).toBe(401);
  });

  test("Dashboard cold load uses <= 2 domain GET requests via /api/overview aggregation", async ({
    page,
  }) => {
    await loginAsAdmin(page);

    const domainGets: string[] = [];
    page.on("request", (req) => {
      if (req.method() !== "GET") return;

      const pathname = new URL(req.url()).pathname;
      if (pathname.startsWith("/api/") && pathname !== "/api/auth/me") {
        domainGets.push(pathname);
      }
    });

    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();
    await expect(page.getByText("Conexão", { exact: true })).toBeVisible();
    await expect(page.getByText("Sons", { exact: true }).first()).toBeVisible();
    await expect(page.getByText("Comandos", { exact: true }).first()).toBeVisible();

    // Allow initial queries to settle
    await page.waitForTimeout(400);

    const uniqueDomainPaths = [...new Set(domainGets)];
    expect(uniqueDomainPaths).toContain("/api/overview");
    expect(uniqueDomainPaths).toContain("/api/queue");
    expect(
      domainGets.length,
      `unexpected total domain GET count on Dashboard cold load: ${domainGets.join(", ")}`,
    ).toBeLessThanOrEqual(2);
    expect(
      uniqueDomainPaths.length,
      `unexpected unique domain GETs on Dashboard cold load: ${uniqueDomainPaths.join(", ")}`,
    ).toBeLessThanOrEqual(2);
    expect(uniqueDomainPaths).not.toContain("/api/sounds");
    expect(uniqueDomainPaths).not.toContain("/api/commands");
    expect(uniqueDomainPaths).not.toContain("/api/auto-channel/status");
  });

  test("navigates directly to every application route without runtime or HTTP errors", async ({
    page,
  }) => {
    await loginAsAdmin(page);

    const routes: Array<[string, RegExp]> = [
      ["/", /Visão geral/i],
      ["/sounds", /Sons/i],
      ["/music", /Música/i],
      ["/videos", /Vídeos/i],
      ["/commands", /Comandos/i],
      ["/voice-triggers", /Comandos de voz/i],
      ["/teamspeak", /TeamSpeak/i],
      ["/discord", /Discord/i],
      ["/history", /Histórico/i],
      ["/diagnostics", /Diagnóstico/i],
      ["/settings", /Configurações/i],
    ];

    for (const [route, heading] of routes) {
      await page.goto(route);
      await expect(page.getByRole("heading", { name: heading }).first()).toBeVisible();
    }
  });

  test("enforces RBAC: non-admin viewer is blocked from admin routes and mutations", async ({
    page,
    guard,
  }) => {
    guard.expectHttpError({ url: "/api/voice-triggers", status: 403 });
    guard.expectHttpError({ url: "/api/host-admin", status: 403 });
    guard.expectHttpError({ url: "/api/settings", status: 403 });

    await loginAsViewer(page);

    // Viewer can load overview
    const overviewRes = await page.request.get("/api/overview");
    expect(overviewRes.status()).toBe(200);

    // Viewer is forbidden from admin endpoints
    expect((await page.request.get("/api/voice-triggers")).status()).toBe(403);
    expect((await page.request.get("/api/host-admin/overview")).status()).toBe(403);
    expect((await page.request.patch("/api/settings", { data: { volume: 50 } })).status()).toBe(
      403,
    );

    // UI still loads Dashboard cleanly for viewer
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();

    // Verify viewer credentials also work via UI logout + login
    guard.expectHttpError({ url: "/api/auth/me", status: 401 });
    await page.getByRole("button", { name: "Sair" }).click();
    await expect(page.getByLabel(/Usuário/i)).toBeVisible();
    await loginViaUi(page, E2E_VIEWER.username, E2E_VIEWER.password);
  });
});
