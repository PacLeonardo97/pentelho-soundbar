import type { ChangeEvent, FocusEvent, InputHTMLAttributes, TextareaHTMLAttributes } from "react";

import { useOutlinedFieldState } from "../hooks/useOutlinedFieldState";
import { cx } from "../lib/class-names";
import { OutlinedField, type OutlinedFieldProps } from "./OutlinedField";

type SingleLineProps = OutlinedFieldProps &
  Omit<InputHTMLAttributes<HTMLInputElement>, "children"> & {
    multiline?: false;
  };

type MultiLineProps = OutlinedFieldProps &
  Omit<TextareaHTMLAttributes<HTMLTextAreaElement>, "children"> & {
    multiline: true;
  };

export type TextFieldProps = SingleLineProps | MultiLineProps;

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
  const state = useOutlinedFieldState(rest.value, rest.defaultValue);
  const inputId = id ?? state.generatedId;
  const helperId = `${inputId}-helper`;
  const describedBy = helperText
    ? cx(rest["aria-describedby"], helperId)
    : rest["aria-describedby"];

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
      shrunk={shrinkLabel || state.focused || state.filled}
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
          "min-h-24 w-full min-w-0 resize-y rounded bg-transparent px-3.5 py-4 text-base leading-relaxed text-slate-100 outline-none disabled:cursor-not-allowed disabled:text-slate-500",
          "placeholder:text-slate-500",
          Boolean(label) &&
            !shrinkLabel &&
            !state.focused &&
            !state.filled &&
            "placeholder:text-transparent",
          tooltip && "pr-11",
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
    </OutlinedField>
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
  const state = useOutlinedFieldState(rest.value, rest.defaultValue);
  const inputId = id ?? state.generatedId;
  const helperId = `${inputId}-helper`;
  const describedBy = helperText
    ? cx(rest["aria-describedby"], helperId)
    : rest["aria-describedby"];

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
      shrunk={shrinkLabel || state.focused || state.filled}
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
          "h-14 w-full min-w-0 rounded bg-transparent px-3.5 text-base text-slate-100 outline-none disabled:cursor-not-allowed disabled:text-slate-500",
          "placeholder:text-slate-500",
          Boolean(label) &&
            !shrinkLabel &&
            !state.focused &&
            !state.filled &&
            "placeholder:text-transparent",
          tooltip && "pr-11",
          rest.type === "number" &&
            "[appearance:textfield] [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none",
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
    </OutlinedField>
  );
}

export function TextField(props: TextFieldProps) {
  return props.multiline ? <MultilineTextField {...props} /> : <SingleLineTextField {...props} />;
}
