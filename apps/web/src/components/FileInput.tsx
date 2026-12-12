import { Upload } from "lucide-react";
import { type InputHTMLAttributes, type ReactNode, type Ref, useRef, useState } from "react";

import { cx } from "../lib/class-names";

export type FileInputProps = Omit<
  InputHTMLAttributes<HTMLInputElement>,
  "type" | "value" | "defaultValue" | "children"
> & {
  ref?: Ref<HTMLInputElement>;
  variant?: "button" | "dropzone" | "hidden";
  label?: ReactNode;
  description?: ReactNode;
  onFilesChange?: (files: File[]) => void;
  resetOnSelect?: boolean;
};

export function FileInput({
  ref,
  variant = "button",
  label = "Selecionar arquivo",
  description,
  className,
  disabled,
  multiple,
  onChange,
  onFilesChange,
  resetOnSelect = false,
  ...rest
}: FileInputProps) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);

  const input = (
    <input
      {...rest}
      ref={(element) => {
        inputRef.current = element;

        if (typeof ref === "function") {
          return ref(element);
        }

        if (ref) {
          ref.current = element;
        }
      }}
      type="file"
      multiple={multiple}
      disabled={disabled}
      className="hidden"
      onChange={(event) => {
        const files = Array.from(event.currentTarget.files ?? []);

        onChange?.(event);
        onFilesChange?.(files);

        if (resetOnSelect) {
          event.currentTarget.value = "";
        }
      }}
    />
  );

  if (variant === "hidden") {
    return input;
  }

  return (
    <div className={cx("min-w-0", className)}>
      {input}

      <button
        type="button"
        disabled={disabled}
        onClick={() => inputRef.current?.click()}
        onDragOver={
          variant === "dropzone"
            ? (event) => {
                event.preventDefault();

                if (!disabled) {
                  setDragging(true);
                }
              }
            : undefined
        }
        onDragLeave={() => setDragging(false)}
        onDrop={
          variant === "dropzone"
            ? (event) => {
                event.preventDefault();
                setDragging(false);

                if (disabled) return;

                const files = Array.from(event.dataTransfer.files);

                onFilesChange?.(multiple ? files : files.slice(0, 1));
              }
            : undefined
        }
        className={cx(
          "cursor-pointer transition-colors",
          "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-blue-500",
          "disabled:cursor-not-allowed disabled:opacity-40",

          variant === "button" &&
            "inline-flex min-h-10 items-center justify-center gap-2 rounded-lg border border-[#30405a] bg-[#222e45] px-4 text-sm text-slate-200 hover:bg-[#2b3a57]",

          variant === "dropzone" &&
            "flex w-full flex-col items-center justify-center gap-3 rounded-xl border border-dashed border-slate-600 bg-[#0f1624] p-6 text-center hover:border-indigo-400",

          variant === "dropzone" && dragging && "border-blue-500 bg-blue-500/10",
        )}
      >
        <Upload size={variant === "dropzone" ? 24 : 16} className="shrink-0" />

        <span className="text-sm font-medium text-slate-200">{label}</span>

        {description && <span className="text-xs text-slate-400">{description}</span>}
      </button>
    </div>
  );
}
