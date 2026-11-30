import { AutoChannelSettings } from "../../components/autoChannel/AutoChannelSettings";
import { PageHeader, Panel } from "../../components/ui";
import { muted } from "../../components/ui-styles";
import { useApi } from "../../hooks/useApi";

export function Settings() {
  const { data } = useApi<Record<string, string | number | boolean>>("/settings");

  return (
    <>
      <PageHeader title="Configurações" />
      <Panel>
        <dl className="divide-y divide-[#2c3749]">
          {data &&
            Object.entries(data).map(([k, v]) => (
              <div className="grid grid-cols-[minmax(0,1fr)_auto] gap-4 py-3 first:pt-0" key={k}>
                <dt className="truncate font-semibold text-slate-200">{k}</dt>
                <dd className="text-slate-400">{String(v)}</dd>
              </div>
            ))}
        </dl>
        <p className={`${muted} mt-5`}>
          As preferências são persistidas no servidor pela API de configurações. O arquivo .env
          contém apenas infraestrutura e credenciais.
        </p>
      </Panel>
      <AutoChannelSettings />
    </>
  );
}
