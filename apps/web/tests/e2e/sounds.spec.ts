import { expect, test } from "@playwright/test";

function wav(milliseconds: number) {
  const samples = milliseconds * 8;
  const buffer = Buffer.alloc(44 + 2 * samples);
  buffer.write("RIFF", 0);
  buffer.writeUInt32LE(buffer.length - 8, 4);
  buffer.write("WAVEfmt ", 8);
  buffer.writeUInt32LE(16, 16);
  buffer.writeUInt16LE(1, 20);
  buffer.writeUInt16LE(1, 22);
  buffer.writeUInt32LE(8000, 24);
  buffer.writeUInt32LE(16000, 28);
  buffer.writeUInt16LE(2, 32);
  buffer.writeUInt16LE(16, 34);
  buffer.write("data", 36);
  buffer.writeUInt32LE(samples * 2, 40);

  for (let i = 0; i < samples; i++) {
    buffer.writeInt16LE(Math.round(Math.sin(i / 5) * 12000), 44 + i * 2);
  }

  return buffer;
}

test("manages sounds without transmitting a local preview", async ({ page }) => {
  let sounds = [
    { id: 1, name: "Buzina", volume: 50, duration_ms: 1000, size_bytes: 1024 },
    { id: 2, name: "Tambor", volume: 70, duration_ms: 2000, size_bytes: 2048 },
  ];
  const uploads: string[] = [];
  let transmissions = 0;
  let failSecond = true;
  await page.route("**/api/**", async (route) => {
    const request = route.request();
    const path = new URL(request.url()).pathname;
    if (path === "/api/sounds" && request.method() === "GET") {
      await route.fulfill({ json: sounds });
    } else if (path === "/api/sounds" && request.method() === "POST") {
      const body = request.postData() ?? "";
      uploads.push(body);
      if (failSecond && body.includes("dois.wav")) {
        failSecond = false;
        await route.fulfill({ status: 400, json: { error: "Falha do segundo arquivo" } });
      } else {
        await route.fulfill({ json: sounds[0] });
      }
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
      buffer: wav(1600),
    })),
  );

  const first = dialog.getByRole("group", { name: "um.wav" });
  const second = dialog.getByRole("group", { name: "dois.wav" });
  await first.getByLabel("Nome do som").fill("Primeiro");

  const marker = first.getByRole("button", { name: "Marcador de início" });
  await marker.scrollIntoViewIfNeeded();

  const position = await marker.boundingBox();
  if (!position) throw new Error("Marcador de recorte ausente");

  const x = position.x + position.width / 2;
  const y = position.y + position.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 40, y, { steps: 4 });
  await page.mouse.up();
  await expect(first.getByLabel("Início (ms)")).not.toHaveValue("0");
  await first.getByLabel("Início (ms)").fill("400");
  await first.getByRole("button", { name: "Marcador de início" }).press("ArrowRight");
  await expect(first.getByLabel("Início (ms)")).toHaveValue("401");
  await first.getByLabel("Fim (ms)").fill("700");
  await second.getByLabel("Início (ms)").fill("200");
  await second.getByRole("button", { name: "Restaurar intervalo" }).click();
  await expect(second.getByLabel("Início (ms)")).toHaveValue("0");
  await second.getByLabel("Fim (ms)").fill("1100");

  await first.getByRole("button", { name: "Reproduzir trecho" }).click();
  await expect(first.getByRole("button", { name: "Pausar" })).toBeVisible();
  await second.getByRole("button", { name: "Reproduzir trecho" }).click();
  await expect(first.getByRole("button", { name: "Reproduzir trecho" })).toBeVisible();
  await expect(second.getByRole("button", { name: "Reproduzir trecho" })).toBeVisible();
  expect(transmissions).toBe(0);

  await dialog.getByRole("button", { name: "Enviar sons" }).click();
  await expect(dialog.getByRole("alert")).toHaveText("Falha do segundo arquivo");
  await expect(first).toHaveCount(0);
  await expect(second.getByLabel("Fim (ms)")).toHaveValue("1100");
  await dialog.getByRole("button", { name: "Enviar sons" }).click();
  await expect(dialog).toHaveCount(0);
  expect(uploads).toHaveLength(3);
  expect(uploads[0]).toContain('name="trim_start_ms"\r\n\r\n401');
  expect(uploads[0]).toContain('name="trim_end_ms"\r\n\r\n700');
  expect(uploads[1]).toContain('name="trim_end_ms"\r\n\r\n1100');
  expect(uploads[2]).toContain('name="trim_end_ms"\r\n\r\n1100');

  await page.getByRole("button", { name: "Excluir Buzina editada" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Excluir som" }).click();
  await expect(table.getByText("Buzina editada")).toHaveCount(0);
});
