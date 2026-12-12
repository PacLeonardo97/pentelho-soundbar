import { useSelector } from "@tanstack/react-form";

import { SelectField, type SelectFieldProps } from "../components/SelectField";
import { Switch, type SwitchProps } from "../components/Switch";
import { TextField, type TextFieldProps } from "../components/TextField";
import { useFieldContext } from "./contexts";

type TextInputProps = Omit<
  Extract<TextFieldProps, { multiline?: false }>,
  "name" | "value" | "onBlur" | "onChange"
>;

export function TextInput(props: TextInputProps) {
  const field = useFieldContext<string>();
  const value = useSelector(field.store, (state) => state.value);

  return (
    <TextField
      {...props}
      name={field.name}
      value={value}
      onBlur={field.handleBlur}
      onChange={(event) => field.handleChange(event.target.value)}
    />
  );
}

export function NumberInput(props: TextInputProps) {
  const field = useFieldContext<number>();
  const value = useSelector(field.store, (state) => state.value);

  return (
    <TextField
      type="number"
      {...props}
      name={field.name}
      value={Number.isNaN(value) ? "" : value}
      onBlur={field.handleBlur}
      onChange={(event) => field.handleChange(Number(event.target.value))}
    />
  );
}

export function SelectInput(props: SelectFieldProps) {
  const field = useFieldContext<string>();
  const value = useSelector(field.store, (state) => state.value);

  return (
    <SelectField
      {...props}
      name={field.name}
      value={value}
      onBlur={field.handleBlur}
      onChange={(event) => field.handleChange(event.target.value)}
    />
  );
}

type TextAreaProps = Omit<
  Extract<TextFieldProps, { multiline: true }>,
  "multiline" | "name" | "value" | "onBlur" | "onChange"
>;

export function TextArea(props: TextAreaProps) {
  const field = useFieldContext<string>();
  const value = useSelector(field.store, (state) => state.value);

  return (
    <TextField
      {...props}
      multiline
      name={field.name}
      value={value}
      onBlur={field.handleBlur}
      onChange={(event) => field.handleChange(event.target.value)}
    />
  );
}

type SwitchInputProps = Omit<SwitchProps, "name" | "checked" | "onBlur" | "onChange">;

export function SwitchInput(props: SwitchInputProps) {
  const field = useFieldContext<boolean>();
  const checked = useSelector(field.store, (state) => state.value);

  return (
    <Switch
      {...props}
      name={field.name}
      checked={checked}
      onBlur={field.handleBlur}
      onChange={(next) => field.handleChange(next)}
    />
  );
}
