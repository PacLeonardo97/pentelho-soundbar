import { X } from "lucide-react";
import {
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  useEffect,
  useId,
  useRef,
} from "react";
import { createPortal } from "react-dom";

import { cx } from "../lib/class-names";
import { Button, Panel, SectionHeading } from "./ui";

const focusableSelector =
  'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

let openModalCount = 0;
let previousBodyOverflow = "";
let previousHtmlOverflow = "";

function lockPageScroll() {
  if (openModalCount === 0) {
    previousBodyOverflow = document.body.style.overflow;
    previousHtmlOverflow = document.documentElement.style.overflow;
    document.body.style.overflow = "hidden";
    document.documentElement.style.overflow = "hidden";
  }

  openModalCount += 1;

  return () => {
    openModalCount = Math.max(0, openModalCount - 1);
    if (openModalCount === 0) {
      document.body.style.overflow = previousBodyOverflow;
      document.documentElement.style.overflow = previousHtmlOverflow;
    }
  };
}

function focusableWithin(container: HTMLElement) {
  return [...container.querySelectorAll(focusableSelector)].filter(
    (element): element is HTMLElement =>
      element instanceof HTMLElement && element.getClientRects().length > 0,
  );
}

export function Modal({
  title,
  description,
  onClose,
  clickOutside = true,
  closeDisabled = false,
  className,
  children,
}: {
  title: string;
  description?: string;
  onClose: () => void;
  clickOutside?: boolean;
  closeDisabled?: boolean;
  className?: string;
  children: ReactNode;
}) {
  const panel = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const close = useRef(onClose);

  useEffect(() => {
    close.current = onClose;
  }, [onClose]);

  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const unlockScroll = lockPageScroll();
    panel.current?.focus();

    return () => {
      unlockScroll();
      previous?.focus();
    };
  }, []);

  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      if (event.key === "Escape") {
        if (closeDisabled) return;
        event.stopPropagation();
        close.current();

        return;
      }

      if (event.key !== "Tab" || !panel.current) return;

      const elements = focusableWithin(panel.current);
      const first = elements.at(0);
      const last = elements.at(-1);
      if (!first || !last) return;

      const active = document.activeElement;

      if (!panel.current.contains(active)) {
        event.preventDefault();
        (event.shiftKey ? last : first).focus();

        return;
      }

      if (event.shiftKey && active === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && active === last) {
        event.preventDefault();
        first.focus();
      }
    }

    document.addEventListener("keydown", onKeyDown);

    return () => document.removeEventListener("keydown", onKeyDown);
  }, [closeDisabled]);

  function onPointerDown(event: ReactPointerEvent<HTMLDivElement>) {
    if (!clickOutside || closeDisabled) return;
    if (panel.current && !panel.current.contains(event.target as Node)) close.current();
  }

  return createPortal(
    <div
      className="fixed inset-0 z-50 grid place-items-center overflow-y-auto bg-black/75 p-4"
      onPointerDown={onPointerDown}
    >
      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
        className={cx("w-full outline-none", className)}
      >
        <Panel className="my-4">
          <SectionHeading id={titleId} title={title} description={description}>
            <Button
              variant="subtle"
              icon
              aria-label="Fechar"
              disabled={closeDisabled}
              onClick={() => close.current()}
            >
              <X size={18} />
            </Button>
          </SectionHeading>
          {children}
        </Panel>
      </div>
    </div>,
    document.body,
  );
}
