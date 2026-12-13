import type { ReactNode } from "react";

import { cx } from "../lib/class-names";
import { FieldHelp } from "./Tooltip";

export type OutlinedFieldProps = {
  label?: ReactNode;
  helperText?: ReactNode;
  tooltip?: string;
  error?: boolean;
  shrinkLabel?: boolean;
  fullWidth?: boolean;
  containerClassName?: string;
  inputClassName?: string;
};

function fieldColors(error: boolean, disabled: boolean, focused: boolean) {
  if (error) return { labelColor: "text-rose-400", borderColor: "border-rose-400" };
  if (disabled) return { labelColor: "text-slate-500", borderColor: "border-slate-700/60" };
  if (focused) return { labelColor: "text-blue-400", borderColor: "border-blue-400" };

  return {
    labelColor: "text-slate-400",
    borderColor: "border-slate-600/80 group-hover:border-slate-300",
  };
}

export function OutlinedField({
  label,
  helperText,
  tooltip,
  helperId,
  inputId,
  error,
  disabled,
  focused,
  shrunk,
  multiline = false,
  fullWidth,
  className,
  containerClassName,
  children,
}: OutlinedFieldProps & {
  helperId: string;
  inputId: string;
  error: boolean;
  disabled: boolean;
  focused: boolean;
  shrunk: boolean;
  multiline?: boolean;
  fullWidth: boolean;
  className?: string;
  children: ReactNode;
}) {
  const { labelColor, borderColor } = fieldColors(error, disabled, focused);

  return (
    <div className={cx("min-w-0", fullWidth && "w-full", className, containerClassName)}>
      <div
        className={cx(
          "group relative flex w-full min-w-0 rounded bg-[#151d2b]/70",
          multiline ? "items-start" : "items-center",
          disabled && "bg-[#121926]/50",
        )}
      >
        {children}
        {label && (
          <label
            htmlFor={inputId}
            className={cx(
              "pointer-events-none absolute left-3.5 z-10 max-w-[calc(100%-2rem)] origin-left truncate font-normal leading-none transition-[top,font-size,color] duration-150 motion-reduce:transition-none",
              shrunk
                ? "pointer-events-auto top-0 -translate-y-1/2 cursor-text text-xs"
                : "top-7 -translate-y-1/2 text-base",
              tooltip && "max-w-[calc(100%-4.5rem)]",
              labelColor,
            )}
          >
            {label}
          </label>
        )}
        {tooltip && (
          <span className="absolute right-3 top-[18px] z-20 hover:z-50 focus-within:z-50">
            <FieldHelp
              label={typeof label === "string" ? label : "campo"}
              text={tooltip}
              align="end"
            />
          </span>
        )}
        <fieldset
          aria-hidden="true"
          className={cx(
            "pointer-events-none absolute inset-x-0 bottom-0 top-[-5px] min-w-0 rounded px-2 transition-colors duration-150 motion-reduce:transition-none",
            focused && !disabled ? "border-2" : "border",
            borderColor,
          )}
        >
          <legend
            className={cx(
              "invisible h-[11px] overflow-hidden whitespace-nowrap text-xs leading-[11px]",
              label && shrunk ? "max-w-full" : "max-w-0",
            )}
          >
            <span className="inline-block px-1">{label || "\u200b"}</span>
          </legend>
        </fieldset>
      </div>
      {helperText && (
        <p
          id={helperId}
          className={cx("mt-1.5 px-3.5 text-xs", error ? "text-rose-400" : "text-slate-400")}
        >
          {helperText}
        </p>
      )}
    </div>
  );
}
