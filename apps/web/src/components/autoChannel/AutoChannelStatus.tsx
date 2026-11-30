import { type ReactNode, useEffect, useState } from "react";

import { useApi } from "../../hooks/useApi";
import {
  type AutoChannelStatus as S,
  formatCountdown,
  secondsLeft,
  stateLabels,
} from "../../types/autoChannel";
import { Panel, SectionHeading } from "../ui";
import { muted } from "../ui-styles";

function Row({ k, v }: { k: string; v: ReactNode }) {
  return (
    <div className="flex justify-between gap-4 py-2.5 text-sm">
      <dt className="text-slate-400">{k}</dt>
      <dd className="truncate text-right font-medium text-slate-200">{v}</dd>
    </div>
  );
}

export function AutoChannelStatus() {
  const { data: s } = useApi<S>("/auto-channel/status");
  if (!s) return null;

  return (
    <Panel className="mt-4">
      <SectionHeading title="Gerenciamento automático de canais">
        <span
          className={`rounded-full px-3 py-1 text-xs font-semibold ${s.enabled ? "bg-emerald-950 text-emerald-300" : "bg-slate-800 text-slate-400"}`}
        >
          {stateLabels[s.state] ?? s.state}
        </span>
      </SectionHeading>
      <dl className="grid divide-y divide-[#2c3749] sm:grid-cols-2 sm:gap-x-8">
        <Row k="Canal atual" v={s.channelName || s.channelId || "—"} />
        <Row k="Usuários no canal" v={s.channelUsers} />
        <Row k="Usuários no servidor" v={s.serverUsers} />
        <Row k="Próximo canal" v={s.nextTarget || "—"} />
        <Row k="Mudança de canal em" v={<Countdown deadline={s.channelChangeAt} />} />
        <Row k="Desconexão em" v={<Countdown deadline={s.disconnectAt} />} />
        <Row k="Reconexão em" v={<Countdown deadline={s.reconnectAt} />} />
      </dl>
      <p className={`${muted} mt-4`}>Último motivo: {s.lastReason || "—"}</p>
    </Panel>
  );
}

function Countdown({ deadline }: { deadline: string | null }) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 1000);

    return () => clearInterval(t);
  }, []);

  return <>{formatCountdown(secondsLeft(deadline, now))}</>;
}
