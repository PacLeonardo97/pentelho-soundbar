import type { ReactNode, SubmitEvent } from "react";

import { cx } from "../../lib/class-names";
import { surface } from "../ui-styles";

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
      className={cx("mb-4 p-5 sm:p-6", surface.panel, className)}
    >
      {children}
    </Tag>
  );
}
