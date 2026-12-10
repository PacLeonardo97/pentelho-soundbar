import type { KeyboardEvent, ReactNode } from "react";
import { useRef } from "react";

import { cx } from "../../lib/class-names";

export type TabItem<T extends string> = {
  value: T;
  label: ReactNode;
  id: string;
  panelId: string;
  disabled?: boolean;
};

export function Tabs<T extends string>({
  value,
  items,
  onChange,
  label,
  disabled = false,
}: {
  value: T;
  items: TabItem<T>[];
  onChange: (value: T) => void;
  label: string;
  disabled?: boolean;
}) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);

  function moveFocus(event: KeyboardEvent<HTMLButtonElement>, current: number) {
    const keys = ["ArrowLeft", "ArrowRight", "Home", "End"];
    if (!keys.includes(event.key)) return;
    event.preventDefault();

    const direction = event.key === "ArrowLeft" ? -1 : 1;
    let next = event.key === "Home" ? 0 : event.key === "End" ? items.length - 1 : current;

    for (let count = 0; count < items.length; count++) {
      if (event.key !== "Home" && event.key !== "End")
        next = (next + direction + items.length) % items.length;

      const item = items[next];
      if (item && !item.disabled) {
        onChange(item.value);
        refs.current[next]?.focus();

        return;
      }

      if (event.key === "Home") next++;
      if (event.key === "End") next--;
    }
  }

  return (
    <div
      className="mb-5 flex flex-wrap border-b border-slate-700"
      role="tablist"
      aria-label={label}
    >
      {items.map((item, index) => {
        const selected = item.value === value;

        return (
          <button
            key={item.value}
            ref={(element) => {
              refs.current[index] = element;
            }}
            id={item.id}
            type="button"
            role="tab"
            aria-selected={selected}
            aria-controls={item.panelId}
            tabIndex={selected ? 0 : -1}
            disabled={disabled || item.disabled}
            onClick={() => onChange(item.value)}
            onKeyDown={(event) => moveFocus(event, index)}
            className={cx(
              "relative -mb-px inline-flex min-h-11 cursor-pointer items-center gap-2 border-b-2 px-4 py-2 text-sm font-medium transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-indigo-300 disabled:cursor-not-allowed disabled:opacity-50",
              selected
                ? "border-blue-500 text-blue-300"
                : "border-transparent text-slate-400 hover:border-slate-500 hover:text-slate-200",
            )}
          >
            {item.label}
          </button>
        );
      })}
    </div>
  );
}
