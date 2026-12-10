import type { ReactNode } from "react";

import { cx } from "../../lib/class-names";
import { muted } from "../ui-styles";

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
