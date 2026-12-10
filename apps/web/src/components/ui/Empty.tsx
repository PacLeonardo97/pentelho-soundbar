import type { ReactNode } from "react";

export function Empty({ children }: { children: ReactNode }) {
  return (
    <div className="rounded-xl border border-dashed border-slate-700 bg-[#111a29] px-5 py-9 text-center text-slate-400">
      {children}
    </div>
  );
}
