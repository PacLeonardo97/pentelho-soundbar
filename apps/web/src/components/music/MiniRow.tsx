import type { ReactNode } from "react";

export function MiniRow({
  title,
  subtitle,
  children,
}: {
  title: string;
  subtitle?: string;
  children?: ReactNode;
}) {
  return (
    <div className="flex min-w-0 items-center justify-between gap-3.5 border-t border-[#2d3b50] py-2.5 first:border-t-0">
      <div className="grid min-w-0 gap-0.5">
        <strong className="truncate text-sm font-medium text-slate-100">{title}</strong>
        {subtitle && <small className="truncate text-[13px] text-slate-400">{subtitle}</small>}
      </div>
      {children && <div className="flex shrink-0 items-center gap-2">{children}</div>}
    </div>
  );
}
