import type { InputHTMLAttributes, ReactNode } from "react";
import { useId } from "react";

import { cx } from "../lib/class-names";
import { FieldHelp } from "./Tooltip";

export type SwitchProps = Omit<InputHTMLAttributes<HTMLInputElement>, "type" | "onChange"> & {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label?: ReactNode;
  description?: ReactNode;
  tooltip?: string;
  labelPlacement?: "start" | "end";
  containerClassName?: string;
};

export function Switch({
  checked,
  onChange,
  label,
  description,
  tooltip,
  labelPlacement = "start",
  disabled = false,
  id,
  className,
  containerClassName,
  ...rest
}: SwitchProps) {
  const generatedId = useId();
  const inputId = id ?? generatedId;

  const control = (
    <span
      className={cx(
        "group relative inline-flex h-[38px] w-[58px] shrink-0 items-center justify-center p-3",
        disabled ? "cursor-not-allowed opacity-50" : "cursor-pointer",
        className,
      )}
    >
      <input
        {...rest}
        id={inputId}
        type="checkbox"
        role="switch"
        checked={checked}
        disabled={disabled}
        aria-checked={checked}
        onChange={(event) => onChange(event.target.checked)}
        className="peer absolute inset-0 z-10 m-0 size-full cursor-inherit opacity-0"
      />
      <span
        aria-hidden="true"
        className={cx(
          "block h-3.5 w-[34px] rounded-full transition-colors duration-150 motion-reduce:transition-none",
          checked ? "bg-blue-400/50" : "bg-white/30",
        )}
      />
      <span
        aria-hidden="true"
        className={cx(
          "pointer-events-none absolute left-[5px] top-1/2 flex size-8 -translate-y-1/2 items-center justify-center rounded-full transition-transform duration-150 ease-out motion-reduce:transition-none peer-focus-visible:ring-2 peer-focus-visible:ring-blue-400/70",
          checked
            ? "translate-x-5 group-hover:bg-blue-400/15"
            : "translate-x-0 group-hover:bg-white/10",
        )}
      >
        <span
          className={cx(
            "block size-5 rounded-full shadow-[0_2px_1px_-1px_rgba(0,0,0,0.45),0_1px_1px_0_rgba(0,0,0,0.3),0_1px_3px_0_rgba(0,0,0,0.25)] transition-colors duration-150 motion-reduce:transition-none",
            checked ? "bg-blue-400" : "bg-slate-200",
          )}
        />
      </span>
    </span>
  );

  if (!label && !description) return control;

  return (
    <label
      htmlFor={inputId}
      className={cx(
        "flex items-center gap-3 select-none",
        labelPlacement === "start" ? "justify-between" : "flex-row-reverse justify-end",
        disabled ? "cursor-not-allowed opacity-60" : "cursor-pointer",
        containerClassName,
      )}
    >
      <span className="min-w-0">
        {label && (
          <span className="inline-flex items-center gap-1.5 text-sm font-medium text-slate-200">
            {label}
            {tooltip && (
              <FieldHelp label={typeof label === "string" ? label : "opção"} text={tooltip} />
            )}
          </span>
        )}
        {description && <span className="mt-0.5 block text-xs text-slate-400">{description}</span>}
      </span>
      {control}
    </label>
  );
}
