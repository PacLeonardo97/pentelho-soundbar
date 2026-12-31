import { useQuery } from "@tanstack/react-query";
import { type ReactNode, useEffect, useState } from "react";

import { resourceOptions } from "../../lib/query-options";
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

function badgeTone(s: S) {
  if (!s.enabled) return "bg-slate-800 text-slate-400";
  if (s.state === "ERROR") return "bg-rose-950 text-rose-300";
  if (s.state === "WAITING_IDLE_TIMEOUT" || s.state === "DISCONNECTING")
    return "bg-amber-950 text-amber-300";

  return "bg-emerald-950 text-emerald-300";
}

export function AutoChannelStatus({ status: providedStatus }: { status?: S | null } = {}) {
  const { data: fetched } = useQuery({
    ...resourceOptions<S>("/auto-channel/status"),
    enabled: providedStatus === undefined,
  });
  const s = providedStatus === undefined ? fetched : providedStatus;
  if (!s) return null;

  const willDisconnect =
    s.enabled &&
    (s.state === "DISCONNECTING" ||
      (s.state === "WAITING_IDLE_TIMEOUT" && Boolean(s.disconnectAt)));

  return (
    <Panel className="mt-4">
      <SectionHeading title="Gerenciamento automático de canais">
        <span className={`rounded-full px-3 py-1 text-xs font-semibold ${badgeTone(s)}`}>
          {stateLabels[s.state] ?? s.state}
        </span>
      </SectionHeading>
      {willDisconnect && (
        <div
          role="status"
          className="mb-4 rounded-lg border border-amber-700/60 bg-amber-950/50 px-3.5 py-2.5 text-sm text-amber-200 tabular-nums"
        >
          {s.state === "DISCONNECTING" ? (
            "Desconectando o bot do servidor TeamSpeak…"
          ) : (
            <>
              O bot irá se desconectar em{" "}
              <strong className="font-semibold text-amber-100">
                <Countdown deadline={s.disconnectAt} />
              </strong>
              {s.lastReason ? ` (${s.lastReason})` : ""}.
            </>
          )}
        </div>
      )}
      <dl className="grid divide-y divide-[#2c3749] sm:grid-cols-2 sm:gap-x-8">
        <Row k="Canal atual" v={s.channelName || s.channelId || "—"} />
        <Row k="Usuários no canal" v={s.channelUsers} />
        <Row k="Usuários no servidor" v={s.serverUsers} />
        <Row k="Próximo canal" v={s.nextTarget || "—"} />
        <Row k="Mudança de canal em" v={<Countdown deadline={s.channelChangeAt} />} />
        <Row k="Reconexão em" v={<Countdown deadline={s.reconnectAt} />} />
      </dl>
      <p className={`${muted} mt-4`}>Último motivo: {s.lastReason || "—"}</p>
    </Panel>
  );
}

function Countdown({ deadline }: { deadline: string | null }) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!deadline) return;

    const t = setInterval(() => setNow(Date.now()), 1000);

    return () => clearInterval(t);
  }, [deadline]);

  return <>{formatCountdown(secondsLeft(deadline, now))}</>;
}
