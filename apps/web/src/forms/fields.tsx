import { useStore } from "@tanstack/react-form";
import type { InputHTMLAttributes, SelectHTMLAttributes, TextareaHTMLAttributes } from "react";

import { useFieldContext } from "./contexts";
export function TextInput(props: InputHTMLAttributes<HTMLInputElement>) {
  const field = useFieldContext<string>();
  const value = useStore(field.store, (state) => state.value);

  return (
    <input
      {...props}
      name={field.name}
      value={value}
      onBlur={field.handleBlur}
      onChange={(event) => field.handleChange(event.target.value)}
    />
  );
}

export function NumberInput(props: InputHTMLAttributes<HTMLInputElement>) {
  const field = useFieldContext<number>();
  const value = useStore(field.store, (state) => state.value);

  return (
    <input
      {...props}
      name={field.name}
      value={value}
      onBlur={field.handleBlur}
      onChange={(event) => field.handleChange(Number(event.target.value))}
    />
  );
}

export function SelectInput(props: SelectHTMLAttributes<HTMLSelectElement>) {
  const field = useFieldContext<string>();
  const value = useStore(field.store, (state) => state.value);

  return (
    <select
      {...props}
      name={field.name}
      value={value}
      onBlur={field.handleBlur}
      onChange={(event) => field.handleChange(event.target.value)}
    />
  );
}

export function TextArea(props: TextareaHTMLAttributes<HTMLTextAreaElement>) {
  const field = useFieldContext<string>();
  const value = useStore(field.store, (state) => state.value);

  return (
    <textarea
      {...props}
      name={field.name}
      value={value}
      onBlur={field.handleBlur}
      onChange={(event) => field.handleChange(event.target.value)}
    />
  );
}
