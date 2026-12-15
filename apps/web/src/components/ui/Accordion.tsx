import { ChevronDown } from "lucide-react";
import type { ReactNode } from "react";

export type AccordionProps = {
  header: ReactNode;
  children: ReactNode;
  defaultOpen?: boolean;
  className?: string;
};

export function Accordion({
  header,
  children,
  defaultOpen = false,
  className = "",
}: AccordionProps) {
  return (
    <details
      open={defaultOpen || undefined}
      className={`group rounded-xl border border-slate-700 ${className}`}
    >
      <summary
        className="
          flex cursor-pointer list-none items-center
          justify-between gap-4 rounded-xl p-4
          transition-colors hover:bg-slate-800/50
          focus-visible:outline-2
          focus-visible:outline-indigo-500
          [&::-webkit-details-marker]:hidden
        "
      >
        <div className="min-w-0 flex-1">{header}</div>

        <ChevronDown
          size={20}
          aria-hidden="true"
          className="
            shrink-0 text-slate-400
            transition-transform duration-200
            group-open:rotate-180
          "
        />
      </summary>

      <div className="grid gap-3 border-t border-slate-700 p-4">{children}</div>
    </details>
  );
}
