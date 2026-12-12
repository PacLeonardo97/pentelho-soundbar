import { type CSSProperties, type InputHTMLAttributes, useState } from "react";

import { cx } from "../lib/class-names";

export type SliderProps = Omit<InputHTMLAttributes<HTMLInputElement>, "type" | "children">;

export function Slider({
  className,
  min = 0,
  max = 100,
  step = 1,
  value,
  defaultValue,
  onChange,
  style,
  ...rest
}: SliderProps) {
  const minimum = Number(min);
  const maximum = Number(max);

  const [internalValue, setInternalValue] = useState(
    Number(defaultValue ?? minimum + (maximum - minimum) / 2),
  );

  const currentValue = Number(value ?? internalValue);

  const progress =
    maximum > minimum
      ? Math.min(100, Math.max(0, ((currentValue - minimum) / (maximum - minimum)) * 100))
      : 0;

  return (
    <input
      {...rest}
      type="range"
      min={min}
      max={max}
      step={step}
      value={value}
      defaultValue={defaultValue}
      onChange={(event) => {
        if (value === undefined) {
          setInternalValue(event.currentTarget.valueAsNumber);
        }

        onChange?.(event);
      }}
      style={
        {
          "--slider-progress": `${progress}%`,
          ...style,
        } as CSSProperties
      }
      className={cx(
        "h-5 w-full min-w-0 cursor-pointer appearance-none bg-transparent",
        "focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-blue-500",
        "disabled:cursor-not-allowed disabled:opacity-40",

        "[&::-webkit-slider-runnable-track]:h-1.5",
        "[&::-webkit-slider-runnable-track]:rounded-full",
        "[&::-webkit-slider-runnable-track]:bg-[linear-gradient(to_right,#3b82f6_0%,#3b82f6_var(--slider-progress),#334155_var(--slider-progress),#334155_100%)]",

        "[&::-webkit-slider-thumb]:-mt-[5px]",
        "[&::-webkit-slider-thumb]:size-4",
        "[&::-webkit-slider-thumb]:appearance-none",
        "[&::-webkit-slider-thumb]:rounded-full",
        "[&::-webkit-slider-thumb]:bg-blue-500",
        "[&::-webkit-slider-thumb]:transition-colors",
        "[&::-webkit-slider-thumb]:hover:bg-blue-400",

        "[&::-moz-range-track]:h-1.5",
        "[&::-moz-range-track]:rounded-full",
        "[&::-moz-range-track]:bg-slate-700",

        "[&::-moz-range-progress]:h-1.5",
        "[&::-moz-range-progress]:rounded-full",
        "[&::-moz-range-progress]:bg-blue-500",

        "[&::-moz-range-thumb]:size-4",
        "[&::-moz-range-thumb]:rounded-full",
        "[&::-moz-range-thumb]:border-0",
        "[&::-moz-range-thumb]:bg-blue-500",

        className,
      )}
    />
  );
}
