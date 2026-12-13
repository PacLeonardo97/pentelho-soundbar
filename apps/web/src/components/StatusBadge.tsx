import type { HTMLAttributes, ReactNode } from "react";

import { cx } from "../lib/class-names";

export type StatusBadgeTone = "success" | "info" | "primary" | "warning" | "danger" | "neutral";

const tones: Record<StatusBadgeTone, string> = {
  success: "border-emerald-700 bg-emerald-500/5 text-emerald-300",
  info: "border-sky-700 bg-sky-500/5 text-sky-300",
  primary: "border-indigo-700 bg-indigo-500/5 text-indigo-300",
  warning: "border-amber-700 bg-amber-500/5 text-amber-300",
  danger: "border-rose-700 bg-rose-500/5 text-rose-300",
  neutral: "border-slate-600 bg-slate-500/5 text-slate-400",
};

const sizes = {
  sm: "gap-1 px-2 py-0.5 text-[11px]",
  md: "gap-1.5 px-2.5 py-0.5 text-xs",
};

export type StatusBadgeProps = Omit<HTMLAttributes<HTMLSpanElement>, "children"> & {
  children: ReactNode;
  tone?: StatusBadgeTone;
  size?: keyof typeof sizes;
  icon?: ReactNode;
  dot?: boolean;
  pulse?: boolean;
};

export function StatusBadge({
  children,
  tone = "neutral",
  size = "md",
  icon,
  dot = true,
  pulse = false,
  className,
  ...rest
}: StatusBadgeProps) {
  return (
    <span
      {...rest}
      className={cx(
        "inline-flex w-fit shrink-0 items-center",
        "whitespace-nowrap rounded-full border",
        "font-medium leading-normal",
        tones[tone],
        sizes[size],
        className,
      )}
    >
      {icon ? (
        <span aria-hidden="true" className="inline-flex shrink-0 items-center">
          {icon}
        </span>
      ) : (
        dot && (
          <span
            aria-hidden="true"
            className={cx(
              "size-1.5 shrink-0 rounded-full bg-current",
              pulse && "motion-safe:animate-pulse",
            )}
          />
        )
      )}

      {children}
    </span>
  );
}
