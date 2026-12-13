import type { ComponentPropsWithRef } from "react";

import { cx } from "../../lib/class-names";

const variants = {
  primary: "border-blue-500 bg-blue-600 text-white hover:enabled:bg-blue-500",
  secondary: "border-slate-600 bg-[#22314c] text-slate-100 hover:enabled:bg-[#2b3c5d]",
  subtle: "border-slate-600 bg-transparent text-slate-300 hover:enabled:bg-[#24334d]",
  danger: "border-rose-800 bg-transparent text-rose-300 hover:enabled:bg-rose-950",
};

export type ButtonProps = ComponentPropsWithRef<"button"> & {
  variant?: keyof typeof variants;
  icon?: boolean;
};

export function Button({ variant = "primary", icon = false, className, ...props }: ButtonProps) {
  return (
    <button
      {...props}
      className={cx(
        "inline-flex shrink-0 cursor-pointer items-center justify-center gap-2 whitespace-nowrap rounded-lg border text-sm font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-50 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-indigo-300",
        icon ? "size-10 p-0" : "min-h-10 px-4 py-2",
        variants[variant],
        className,
      )}
    />
  );
}
