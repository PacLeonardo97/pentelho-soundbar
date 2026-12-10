import type { ReactNode } from "react";

import { cx } from "../../lib/class-names";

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
