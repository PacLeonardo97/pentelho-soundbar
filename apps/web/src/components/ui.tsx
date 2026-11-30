import type { ButtonHTMLAttributes, FormEvent, ReactNode } from "react";

import { cx } from "../lib/class-names";
import { muted } from "./ui-styles";

const variants = {
  primary: "border-blue-500 bg-blue-600 text-white hover:enabled:bg-blue-500",
  secondary: "border-slate-600 bg-[#22314c] text-slate-100 hover:enabled:bg-[#2b3c5d]",
  subtle: "border-slate-600 bg-transparent text-slate-300 hover:enabled:bg-[#24334d]",
  danger: "border-rose-800 bg-transparent text-rose-300 hover:enabled:bg-rose-950",
};

export function Button({
  variant = "primary",
  icon = false,
  className,
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: keyof typeof variants; icon?: boolean }) {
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

export function Panel({
  children,
  className,
  as: Tag = "section",
  onSubmit,
  ...rest
}: {
  children: ReactNode;
  className?: string;
  as?: "section" | "div" | "form";
  onSubmit?: (e: FormEvent<HTMLFormElement>) => void;
  "aria-labelledby"?: string;
}) {
  return (
    <Tag
      {...rest}
      onSubmit={onSubmit as never}
      className={cx(
        "rounded-2xl border border-[#2a3547] bg-[#141d2b] p-5 shadow-lg shadow-black/10 sm:p-6",
        className,
      )}
    >
      {children}
    </Tag>
  );
}

export function SectionHeading({
  title,
  description,
  id,
  children,
  level = 2,
}: {
  title: string;
  description?: string;
  id?: string;
  children?: ReactNode;
  level?: 2 | 3;
}) {
  const H = level === 2 ? "h2" : "h3";

  return (
    <div className="mb-5 flex items-start justify-between gap-4">
      <div className="min-w-0">
        <H
          id={id}
          className={cx(
            "font-semibold leading-snug text-slate-100",
            level === 2 ? "text-xl" : "text-base",
          )}
        >
          {title}
        </H>
        {description && <p className={cx(muted, "mt-1")}>{description}</p>}
      </div>
      {children}
    </div>
  );
}

export function PageHeader({ title, description }: { title: string; description?: string }) {
  return (
    <header className="pb-6 pt-8">
      <h1 className="text-3xl font-bold tracking-tight text-slate-50">{title}</h1>
      {description && <p className="mt-2 text-slate-400">{description}</p>}
    </header>
  );
}

export function CountBadge({ value }: { value: number }) {
  return (
    <span className="inline-grid h-7 min-w-7 shrink-0 place-items-center rounded-full bg-[#233252] px-2 text-[13px] font-bold text-blue-200">
      {value}
    </span>
  );
}

export function Empty({ children }: { children: ReactNode }) {
  return (
    <div className="rounded-xl border border-dashed border-slate-700 bg-[#111a29] px-5 py-9 text-center text-slate-400">
      {children}
    </div>
  );
}

export function Alert({
  children,
  tone = "error",
}: {
  children: ReactNode;
  tone?: "error" | "success";
}) {
  return (
    <div
      role={tone === "error" ? "alert" : "status"}
      className={cx(
        "rounded-xl border px-4 py-3 text-sm",
        tone === "error"
          ? "border-rose-700 bg-rose-950/60 text-rose-200"
          : "border-emerald-700 bg-emerald-950/50 text-emerald-200",
      )}
    >
      {children}
    </div>
  );
}
