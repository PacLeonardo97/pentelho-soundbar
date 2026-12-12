import type { ReactNode, SubmitEvent } from "react";

import { cx } from "../../lib/class-names";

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
  onSubmit?: (e: SubmitEvent<HTMLFormElement>) => void;
  "aria-labelledby"?: string;
}) {
  return (
    <Tag
      {...rest}
      onSubmit={onSubmit as never}
      className={cx(
        "mb-4 rounded-2xl border border-[#2a3547] bg-[#141d2b] p-5 shadow-lg shadow-black/10 sm:p-6",
        className,
      )}
    >
      {children}
    </Tag>
  );
}
