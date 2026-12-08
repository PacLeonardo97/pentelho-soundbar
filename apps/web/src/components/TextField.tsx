import type {
  ChangeEvent,
  FocusEvent,
  InputHTMLAttributes,
  ReactNode,
  TextareaHTMLAttributes,
} from "react";
import { useId, useState } from "react";

import { cx } from "../lib/class-names";
import { FieldHelp } from "./Tooltip";

type BaseProps = {
  label?: ReactNode;
  helperText?: ReactNode;
  tooltip?: string;
  error?: boolean;
  shrinkLabel?: boolean;
  fullWidth?: boolean;
  containerClassName?: string;
  inputClassName?: string;
};

type SingleLineProps = BaseProps &
  Omit<InputHTMLAttributes<HTMLInputElement>, "children"> & {
    multiline?: false;
  };

type MultiLineProps = BaseProps &
  Omit<TextareaHTMLAttributes<HTMLTextAreaElement>, "children"> & {
    multiline: true;
  };

export type TextFieldProps = SingleLineProps | MultiLineProps;

function hasTextValue(value: unknown): boolean {
  return value !== undefined && value !== null && String(value).length > 0;
}

function outlineBorderClass(error: boolean, disabled: boolean, focused: boolean) {
  if (error) return focused ? "border-2 border-rose-400" : "border border-rose-500";
  if (disabled) return "border border-slate-700/60";
  if (focused) return "border-2 border-blue-400";

  return "border border-slate-600/80 group-hover:border-slate-400";
}

function labelColorClass(error: boolean, disabled: boolean, focused: boolean) {
  if (error) return "text-rose-400";
  if (disabled) return "text-slate-500";
  if (focused) return "text-blue-400";

  return "text-slate-400";
}

function useFieldFocusState(value: unknown, defaultValue: unknown) {
  const generatedId = useId();
  const [focused, setFocused] = useState(false);
  const [uncontrolledFilled, setUncontrolledFilled] = useState(() => hasTextValue(defaultValue));
  const controlled = value !== undefined;
  const filled = controlled ? hasTextValue(value) : uncontrolledFilled;

  return { generatedId, focused, setFocused, controlled, filled, setUncontrolledFilled };
}

function OutlineFrame({
  label,
  helperText,
  tooltip,
  helperId,
  inputId,
  error,
  disabled,
  focused,
  shrunk,
  multiline,
  fullWidth,
  className,
  containerClassName,
  children,
}: {
  label?: ReactNode;
  helperText?: ReactNode;
  tooltip?: string;
  helperId: string;
  inputId: string;
  error: boolean;
  disabled: boolean;
  focused: boolean;
  shrunk: boolean;
  multiline: boolean;
  fullWidth: boolean;
  className?: string;
  containerClassName?: string;
  children: ReactNode;
}) {
  return (
    <div className={cx("min-w-0", fullWidth && "w-full", className, containerClassName)}>
      <div
        className={cx(
          "group relative flex w-full min-w-0 rounded-lg bg-[#151d2b]/70",
          multiline ? "items-start" : "items-center",
          disabled && "bg-[#121926]/50",
        )}
      >
        {children}
        {tooltip && (
          <span className={cx("z-20 shrink-0 pr-2.5", multiline && "pt-2.5")}>
            <FieldHelp
              label={typeof label === "string" ? label : "campo"}
              text={tooltip}
              align="end"
            />
          </span>
        )}
        {label && (
          <label
            htmlFor={inputId}
            className={cx(
              "pointer-events-none absolute origin-top-left truncate transition-all duration-150 ease-out motion-reduce:transition-none",
              shrunk
                ? "-top-2 left-3 max-w-[calc(100%-24px)] text-xs font-medium leading-none"
                : multiline
                  ? "left-3.5 top-3 max-w-[calc(100%-28px)] text-sm"
                  : "left-3.5 top-1/2 max-w-[calc(100%-28px)] -translate-y-1/2 text-sm",
              labelColorClass(error, disabled, focused),
            )}
          >
            {label}
          </label>
        )}
        <fieldset
          aria-hidden="true"
          className={cx(
            "pointer-events-none absolute inset-0 -top-[5px] m-0 overflow-hidden rounded-lg px-2.5 transition-colors duration-150 motion-reduce:transition-none",
            outlineBorderClass(error, disabled, focused),
          )}
        >
          <legend
            className={cx(
              "block h-[11px] overflow-hidden whitespace-nowrap text-xs font-medium leading-none transition-[max-width,padding] duration-150 ease-out motion-reduce:transition-none",
              label && shrunk ? "max-w-full px-1.5" : "max-w-0 p-0",
            )}
          >
            {label ? <span className="invisible px-0.5">{label}</span> : null}
          </legend>
        </fieldset>
      </div>
      {helperText && (
        <p
          id={helperId}
          className={cx("mt-1.5 px-3 text-xs", error ? "text-rose-400" : "text-slate-400")}
        >
          {helperText}
        </p>
      )}
    </div>
  );
}

function MultilineTextField(props: MultiLineProps) {
  const {
    label,
    helperText,
    tooltip,
    error = false,
    shrinkLabel = false,
    fullWidth = true,
    className,
    containerClassName,
    inputClassName,
    id,
    disabled = false,
    multiline,
    onFocus,
    onBlur,
    onChange,
    ...rest
  } = props;
  const state = useFieldFocusState(rest.value, rest.defaultValue);
  const inputId = id ?? state.generatedId;
  const helperId = `${inputId}-helper`;
  const shrunk = Boolean(label) && (shrinkLabel || state.focused || state.filled);
  const describedBy = helperText
    ? cx(rest["aria-describedby"], helperId)
    : rest["aria-describedby"];

  return (
    <OutlineFrame
      label={label}
      helperText={helperText}
      tooltip={tooltip}
      helperId={helperId}
      inputId={inputId}
      error={error}
      disabled={disabled}
      focused={state.focused}
      shrunk={shrunk}
      multiline={multiline}
      fullWidth={fullWidth}
      className={className}
      containerClassName={containerClassName}
    >
      <textarea
        {...rest}
        id={inputId}
        disabled={disabled}
        aria-invalid={error || undefined}
        aria-describedby={describedBy}
        className={cx(
          "min-h-24 w-full min-w-0 resize-y bg-transparent px-3.5 py-3 text-sm leading-relaxed text-slate-100 outline-none disabled:cursor-not-allowed disabled:text-slate-500",
          label && !shrunk ? "placeholder:text-transparent" : "placeholder:text-slate-500",
          inputClassName,
        )}
        onFocus={(event: FocusEvent<HTMLTextAreaElement>) => {
          state.setFocused(true);
          onFocus?.(event);
        }}
        onBlur={(event: FocusEvent<HTMLTextAreaElement>) => {
          state.setFocused(false);
          onBlur?.(event);
        }}
        onChange={(event: ChangeEvent<HTMLTextAreaElement>) => {
          if (!state.controlled) state.setUncontrolledFilled(event.target.value.length > 0);
          onChange?.(event);
        }}
      />
    </OutlineFrame>
  );
}

function SingleLineTextField(props: SingleLineProps) {
  const {
    label,
    helperText,
    tooltip,
    error = false,
    shrinkLabel = false,
    fullWidth = true,
    className,
    containerClassName,
    inputClassName,
    id,
    disabled = false,
    multiline = false,
    onFocus,
    onBlur,
    onChange,
    ...rest
  } = props;
  const state = useFieldFocusState(rest.value, rest.defaultValue);
  const inputId = id ?? state.generatedId;
  const helperId = `${inputId}-helper`;
  const shrunk = Boolean(label) && (shrinkLabel || state.focused || state.filled);
  const describedBy = helperText
    ? cx(rest["aria-describedby"], helperId)
    : rest["aria-describedby"];

  return (
    <OutlineFrame
      label={label}
      helperText={helperText}
      tooltip={tooltip}
      helperId={helperId}
      inputId={inputId}
      error={error}
      disabled={disabled}
      focused={state.focused}
      shrunk={shrunk}
      multiline={multiline}
      fullWidth={fullWidth}
      className={className}
      containerClassName={containerClassName}
    >
      <input
        {...rest}
        id={inputId}
        disabled={disabled}
        aria-invalid={error || undefined}
        aria-describedby={describedBy}
        className={cx(
          "h-11 w-full min-w-0 bg-transparent px-3.5 text-sm text-slate-100 outline-none disabled:cursor-not-allowed disabled:text-slate-500",
          label && !shrunk ? "placeholder:text-transparent" : "placeholder:text-slate-500",
          inputClassName,
        )}
        onFocus={(event: FocusEvent<HTMLInputElement>) => {
          state.setFocused(true);
          onFocus?.(event);
        }}
        onBlur={(event: FocusEvent<HTMLInputElement>) => {
          state.setFocused(false);
          onBlur?.(event);
        }}
        onChange={(event: ChangeEvent<HTMLInputElement>) => {
          if (!state.controlled) state.setUncontrolledFilled(event.target.value.length > 0);
          onChange?.(event);
        }}
      />
    </OutlineFrame>
  );
}

export function TextField(props: TextFieldProps) {
  return props.multiline ? <MultilineTextField {...props} /> : <SingleLineTextField {...props} />;
}
