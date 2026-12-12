import { ChevronDown } from "lucide-react";
import type { SelectHTMLAttributes } from "react";

import { useOutlinedFieldState } from "../hooks/useOutlinedFieldState";
import { cx } from "../lib/class-names";
import { OutlinedField, type OutlinedFieldProps } from "./OutlinedField";

export type SelectFieldProps = OutlinedFieldProps & SelectHTMLAttributes<HTMLSelectElement>;

export function SelectField({
  label,
  helperText,
  tooltip,
  error = false,
  shrinkLabel = false,
  fullWidth = true,
  containerClassName,
  inputClassName,
  className,
  id,
  disabled = false,
  onFocus,
  onBlur,
  onChange,
  children,
  ...rest
}: SelectFieldProps) {
  const state = useOutlinedFieldState(rest.value, rest.defaultValue);
  const inputId = id ?? state.generatedId;
  const helperId = `${inputId}-helper`;
  const shrunk = shrinkLabel || state.focused || state.filled;

  return (
    <OutlinedField
      label={label}
      helperText={helperText}
      tooltip={tooltip}
      helperId={helperId}
      inputId={inputId}
      error={error}
      disabled={disabled}
      focused={state.focused}
      shrunk={shrunk}
      fullWidth={fullWidth}
      containerClassName={containerClassName}
      className={className}
    >
      <select
        {...rest}
        id={inputId}
        disabled={disabled}
        aria-invalid={error || undefined}
        aria-describedby={
          helperText ? cx(rest["aria-describedby"], helperId) : rest["aria-describedby"]
        }
        className={cx(
          "h-14 w-full min-w-0 appearance-none rounded bg-transparent px-3.5 pr-10 text-base text-slate-100 outline-none disabled:cursor-not-allowed disabled:text-slate-500 [&>option]:bg-[#151d2b] [&>option]:text-slate-100",
          tooltip && "pr-16",
          Boolean(label) && !shrunk && "text-transparent",
          inputClassName,
        )}
        onFocus={(event) => {
          state.setFocused(true);
          onFocus?.(event);
        }}
        onBlur={(event) => {
          state.setFocused(false);
          onBlur?.(event);
        }}
        onChange={(event) => {
          if (!state.controlled) state.setUncontrolledFilled(event.target.value.length > 0);
          onChange?.(event);
        }}
      >
        {children}
      </select>
      <ChevronDown
        size={20}
        aria-hidden="true"
        className={cx(
          "pointer-events-none absolute top-[18px] text-slate-400",
          tooltip ? "right-9" : "right-3",
          disabled && "text-slate-600",
        )}
      />
    </OutlinedField>
  );
}
