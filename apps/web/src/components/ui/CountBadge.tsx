export function CountBadge({ value }: { value: number }) {
  return (
    <span className="inline-grid h-7 min-w-7 shrink-0 place-items-center rounded-full bg-[#233252] px-2 text-[13px] font-bold text-blue-200">
      {value}
    </span>
  );
}
