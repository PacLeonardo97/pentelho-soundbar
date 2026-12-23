import { expect, test } from "@playwright/test";

test("manages sounds without transmitting a local preview", async ({ page }) => {
  let sounds = [
    { id: 1, name: "Buzina", volume: 50, duration_ms: 1000, size_bytes: 1024 },
    { id: 2, name: "Tambor", volume: 70, duration_ms: 2000, size_bytes: 2048 },
  ];
  const uploads: string[] = [];
  let transmissions = 0;
  await page.route("**/api/**", async (route) => {
    const request = route.request();
    const path = new URL(request.url()).pathname;
    if (path === "/api/sounds" && request.method() === "GET") {
      await route.fulfill({ json: sounds });
    } else if (path === "/api/sounds" && request.method() === "POST") {
      uploads.push(request.postData() ?? "");
      await route.fulfill({ json: sounds[0] });
    } else if (path === "/api/sounds/1" && request.method() === "PATCH") {
      sounds[0] = { ...sounds[0]!, ...request.postDataJSON() };
      await route.fulfill({ json: sounds[0] });
    } else if (path === "/api/sounds/1" && request.method() === "DELETE") {
      sounds = sounds.filter(({ id }) => id !== 1);
      await route.fulfill({ json: { ok: true } });
    } else if (path.includes("/history") || path === "/api/queue") {
      await route.fulfill({ json: { data: [], meta: { total: 0, totalPages: 0 } } });
    } else {
      if (path === "/api/playback/play") transmissions++;
      await route.fulfill({ json: [] });
    }
  });

  await page.goto("/tests/e2e/harness.html?fixture=sounds");

  const table = page.getByRole("table").filter({ hasText: "Tamanho" });
  await expect(table.getByText("1 KB", { exact: true })).toBeVisible();
  await page.getByLabel("Pesquisar sons").fill("Buzina");
  await expect(table.getByText("Tambor")).toHaveCount(0);
  await page.getByRole("button", { name: "Prévia de Buzina" }).click();
  await expect(page.getByLabel("Progresso da prévia")).toBeVisible();
  expect(transmissions).toBe(0);

  await page.getByRole("button", { name: "Editar Buzina" }).click();
  await page.getByLabel("Nome do som").fill("Buzina editada");
  await page.getByRole("button", { name: "Salvar alterações" }).click();
  await expect(table.getByText("Buzina editada")).toBeVisible();

  const slider = page.getByRole("slider", { name: "Volume de Buzina editada" });
  await slider.press("End");
  await expect.poll(() => sounds[0]?.volume).toBe(100);
  await page.reload();
  await expect(slider).toHaveValue("100");

  await page.getByRole("button", { name: "Enviar som", exact: true }).click();

  const dialog = page.getByRole("dialog");
  await dialog.locator('input[type="file"]').setInputFiles(
    ["um.wav", "dois.wav"].map((name) => ({
      name,
      mimeType: "audio/wav",
      buffer: Buffer.from("fixture"),
    })),
  );
  await dialog.getByLabel("Nome do som").first().fill("Primeiro");
  await dialog.getByRole("button", { name: "Enviar sons" }).click();
  await expect(dialog).toHaveCount(0);
  expect(uploads).toHaveLength(2);
  expect(uploads[0]).toContain("Primeiro");
  expect(uploads[1]).toContain("dois");

  await page.getByRole("button", { name: "Excluir Buzina editada" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Excluir som" }).click();
  await expect(table.getByText("Buzina editada")).toHaveCount(0);
});
