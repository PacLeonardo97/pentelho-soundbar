import { Check, Copy, ExternalLink, Magnet } from "lucide-react";
import { useEffect, useState } from "react";

type HistorySourceLinkProps = {
  url?: string | null;
};

function parseSafeSourceUrl(
  raw?: string | null,
): { kind: "youtube" | "magnet"; href: string } | null {
  if (!raw) return null;

  const trimmed = raw.trim();
  if (/^magnet:\?/i.test(trimmed)) return { kind: "magnet", href: trimmed };

  if (/^https?:\/\//i.test(trimmed)) {
    try {
      const parsed = new URL(trimmed);
      if (parsed.protocol === "https:" || parsed.protocol === "http:")
        return { kind: "youtube", href: parsed.href };
    } catch {
      return null;
    }
  }

  return null;
}

export function HistorySourceLink({ url }: HistorySourceLinkProps) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;

    const timer = window.setTimeout(() => setCopied(false), 2000);

    return () => window.clearTimeout(timer);
  }, [copied]);

  const link = parseSafeSourceUrl(url);
  if (!link) return null;

  const isMagnet = link.kind === "magnet";

  const copyLink = () => {
    if (!navigator.clipboard?.writeText) return;
    void navigator.clipboard.writeText(link.href).then(() => setCopied(true));
  };

  return (
    <div className="mt-1 flex min-w-0 items-center gap-1.5 text-xs">
      <a
        href={link.href}
        target={isMagnet ? undefined : "_blank"}
        rel={isMagnet ? undefined : "noopener noreferrer"}
        title={link.href}
        className="inline-flex min-w-0 max-w-full items-center gap-1 text-indigo-300 transition-colors hover:text-indigo-200 hover:underline"
      >
        {isMagnet ? (
          <Magnet size={13} className="shrink-0" aria-hidden="true" />
        ) : (
          <ExternalLink size={13} className="shrink-0" aria-hidden="true" />
        )}
        <span className="truncate font-mono">{link.href}</span>
      </a>
      <button
        type="button"
        onClick={copyLink}
        aria-label={isMagnet ? "Copiar link magnet" : "Copiar link"}
        title={copied ? "Copiado!" : isMagnet ? "Copiar magnet" : "Copiar link"}
        className="inline-flex shrink-0 items-center justify-center rounded p-1 text-slate-400 transition-colors hover:bg-[#223252] hover:text-slate-100"
      >
        {copied ? <Check size={13} className="text-emerald-400" /> : <Copy size={13} />}
      </button>
    </div>
  );
}
