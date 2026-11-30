import { Panel } from "./ui";

export function Card({ title, value }: { title: string; value: string | number }) {
  return (
    <Panel as="div" className="flex min-w-0 flex-col gap-3">
      <small className="text-sm text-slate-400">{title}</small>
      <strong className="truncate text-2xl font-semibold text-slate-50">{value}</strong>
    </Panel>
  );
}
