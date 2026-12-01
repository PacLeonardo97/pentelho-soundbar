import { StrictMode } from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";

import { Modal } from "../src/components/Modal";

const delay = () => new Promise((resolve) => setTimeout(resolve, 60));

let checks = 0;

function check(value: unknown, message: string): asserts value {
  checks++;
  if (!value) throw new Error(message);
}

type Config = { open: boolean; clickOutside: boolean; closeDisabled: boolean };

async function run() {
  const root = createRoot(document.getElementById("root")!);
  let closes = 0;
  const closeCount = () => closes;
  let config: Config = { open: false, clickOutside: true, closeDisabled: false };

  function render() {
    flushSync(() =>
      root.render(
        <StrictMode>
          <button id="trigger" type="button">
            Abrir
          </button>
          {config.open && (
            <Modal
              title="Diálogo de teste"
              description="Descrição do diálogo"
              onClose={close}
              clickOutside={config.clickOutside}
              closeDisabled={config.closeDisabled}
              className="max-w-md"
            >
              <input id="modal-first" defaultValue="rascunho" />
              <button id="modal-inside" type="button">
                Dentro
              </button>
            </Modal>
          )}
        </StrictMode>,
      ),
    );
  }

  function close() {
    closes++;
    config = { ...config, open: false };
    render();
  }

  const dialog = () => document.querySelector('[role="dialog"]');
  const overlay = () => dialog()?.parentElement;
  const outside = () =>
    overlay()!.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
  const press = (key: string, shiftKey = false) =>
    document.dispatchEvent(new KeyboardEvent("keydown", { key, shiftKey, bubbles: true }));
  const header = () => document.querySelector('button[aria-label="Fechar"]') as HTMLButtonElement;

  render();
  await delay();

  const trigger = document.getElementById("trigger")!;
  trigger.focus();
  config = { ...config, open: true };
  render();
  await delay();

  const current = dialog();
  check(current, "the dialog must be mounted");
  check(current.getAttribute("aria-modal") === "true", "the dialog must be modal");
  check(current.classList.contains("max-w-md"), "the className prop must size the dialog box");
  check(
    document.getElementById(current.getAttribute("aria-labelledby") ?? "")?.textContent ===
      "Diálogo de teste",
    "aria-labelledby must reference the dialog title",
  );
  check(current.contains(document.activeElement), "opening must move focus into the dialog");

  press("Escape");
  await delay();
  check(closeCount() === 1, "Escape must close the modal");
  check(!dialog(), "the dialog must unmount after Escape");
  check(document.activeElement === trigger, "closing must return focus to the trigger");

  config = { ...config, open: true };
  render();
  await delay();
  outside();
  await delay();
  check(closeCount() === 2, "a click outside must close the modal when clickOutside is true");
  check(!dialog(), "the dialog must unmount after a click outside");

  config = { ...config, open: true };
  render();
  await delay();
  document
    .getElementById("modal-inside")!
    .dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
  await delay();
  check(closeCount() === 2 && Boolean(dialog()), "a click inside the dialog must not close it");

  header().click();
  await delay();
  check(closeCount() === 3 && !dialog(), "the header button must close the modal");

  config = { ...config, open: true, clickOutside: false };
  render();
  await delay();
  outside();
  await delay();
  check(
    closeCount() === 3 && Boolean(dialog()),
    "a click outside must keep the modal open when clickOutside is false",
  );
  press("Escape");
  await delay();
  check(closeCount() === 4 && !dialog(), "Escape must close even when clickOutside is false");

  config = { ...config, open: true, closeDisabled: true };
  render();
  await delay();
  outside();
  press("Escape");
  await delay();
  check(
    closeCount() === 4 && Boolean(dialog()),
    "a blocked dialog must ignore Escape and clicks outside",
  );
  check(header().disabled, "the header button must be disabled while closing is blocked");
  header().click();
  await delay();
  check(
    closeCount() === 4 && Boolean(dialog()),
    "a disabled header button must not close the modal",
  );

  config = { ...config, closeDisabled: false };
  render();
  await delay();

  const inside = document.getElementById("modal-inside")!;
  inside.focus();
  inside.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
  await delay();
  check(
    document.activeElement === header(),
    "Tab from the last element must wrap to the first element",
  );
  document.activeElement!.dispatchEvent(
    new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true }),
  );
  await delay();
  check(
    document.activeElement === inside,
    "Shift+Tab from the first element must wrap to the last element",
  );

  flushSync(() => root.unmount());

  return { checks, closes };
}

declare global {
  interface Window {
    runModalBrowserChecks: () => Promise<Awaited<ReturnType<typeof run>>>;
  }
}
window.runModalBrowserChecks = run;
