import { useId, useState } from "react";

function hasValue(value: unknown) {
  return value !== undefined && value !== null && String(value).length > 0;
}

export function useOutlinedFieldState(value: unknown, defaultValue: unknown) {
  const generatedId = useId();
  const [focused, setFocused] = useState(false);
  const [uncontrolledFilled, setUncontrolledFilled] = useState(() => hasValue(defaultValue));
  const controlled = value !== undefined;
  const filled = controlled ? hasValue(value) : uncontrolledFilled;

  return { generatedId, focused, setFocused, controlled, filled, setUncontrolledFilled };
}
