import { expect, test } from "./fixtures/runtime-guard";

test.describe("Modal dialog accessibility and focus management", () => {
  test("enforces ARIA attributes, Escape/outside/header close, closeDisabled, and focus trap (19 checks)", async ({
    page,
  }) => {
    await page.goto("/tests/e2e/harness.html?fixture=modal");

    const trigger = page.locator("#trigger");
    const dialog = page.locator('[role="dialog"]');
    const closeBtn = page.locator('button[aria-label="Fechar"]');

    // Open modal from focused trigger
    await trigger.focus();
    await page.evaluate(() => window.__e2e?.setModalConfig?.({ open: true }));

    // 1-5. Mounted, aria-modal, className, aria-labelledby, focus inside dialog
    await expect(dialog).toBeVisible();
    await expect(dialog).toHaveAttribute("aria-modal", "true");
    await expect(dialog).toHaveClass(/max-w-md/);

    const labelledByTitle = await page.evaluate(() => {
      const dlg = document.querySelector('[role="dialog"]')!;
      const labelId = dlg.getAttribute("aria-labelledby") ?? "";

      return {
        titleText: document.getElementById(labelId)?.textContent,
        focusInside: dlg.contains(document.activeElement),
      };
    });
    expect(labelledByTitle.titleText).toBe("Diálogo de teste");
    expect(labelledByTitle.focusInside).toBe(true);

    // 6-8. Escape closes, unmounts, returns focus to trigger
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    expect(await page.evaluate(() => window.__e2e?.getModalCloses?.())).toBe(1);
    await expect(trigger).toBeFocused();

    // 9-10. Click outside closes when clickOutside is true
    await page.evaluate(() => window.__e2e?.setModalConfig?.({ open: true }));
    await expect(dialog).toBeVisible();
    await page.evaluate(() => {
      const overlay = document.querySelector('[role="dialog"]')?.parentElement;
      overlay?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    });
    await expect(dialog).toHaveCount(0);
    expect(await page.evaluate(() => window.__e2e?.getModalCloses?.())).toBe(2);

    // 11. Click inside does not close
    await page.evaluate(() => window.__e2e?.setModalConfig?.({ open: true }));
    await expect(dialog).toBeVisible();
    await page.evaluate(() => {
      document
        .getElementById("modal-inside")!
        .dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    });
    await expect(dialog).toBeVisible();
    expect(await page.evaluate(() => window.__e2e?.getModalCloses?.())).toBe(2);

    // 12. Header close button closes modal
    await closeBtn.click();
    await expect(dialog).toHaveCount(0);
    expect(await page.evaluate(() => window.__e2e?.getModalCloses?.())).toBe(3);

    // 13-14. clickOutside=false ignores outside click, Escape still closes
    await page.evaluate(() => window.__e2e?.setModalConfig?.({ open: true, clickOutside: false }));
    await expect(dialog).toBeVisible();
    await page.evaluate(() => {
      const overlay = document.querySelector('[role="dialog"]')?.parentElement;
      overlay?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    });
    await expect(dialog).toBeVisible();
    expect(await page.evaluate(() => window.__e2e?.getModalCloses?.())).toBe(3);

    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    expect(await page.evaluate(() => window.__e2e?.getModalCloses?.())).toBe(4);

    // 15-17. closeDisabled=true ignores outside click & Escape, disables header button
    await page.evaluate(() => window.__e2e?.setModalConfig?.({ open: true, closeDisabled: true }));
    await expect(dialog).toBeVisible();
    await page.evaluate(() => {
      const overlay = document.querySelector('[role="dialog"]')?.parentElement;
      overlay?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    });
    await page.keyboard.press("Escape");
    await expect(dialog).toBeVisible();
    expect(await page.evaluate(() => window.__e2e?.getModalCloses?.())).toBe(4);
    await expect(closeBtn).toBeDisabled();
    await closeBtn.click({ force: true });
    await expect(dialog).toBeVisible();
    expect(await page.evaluate(() => window.__e2e?.getModalCloses?.())).toBe(4);

    // 18-19. Focus trap Tab / Shift+Tab wrapping
    await page.evaluate(() => window.__e2e?.setModalConfig?.({ closeDisabled: false }));

    const insideBtn = page.locator("#modal-inside");
    await insideBtn.focus();
    await page.keyboard.press("Tab");
    await expect(closeBtn).toBeFocused();
    await page.keyboard.press("Shift+Tab");
    await expect(insideBtn).toBeFocused();
  });
});
