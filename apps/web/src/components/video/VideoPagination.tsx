import { ChevronLeft, ChevronRight } from "lucide-react";

import type { VideoList } from "../../types/video";
import { Button } from "../ui";

export function VideoPagination({
  meta,
  onPage,
}: {
  meta?: VideoList<unknown>["meta"];
  onPage: (page: number) => void;
}) {
  if (!meta || meta.totalPages <= 1) return null;

  return (
    <nav
      className="mt-5 flex items-center justify-between gap-3 border-t border-[#2d3b50] pt-4"
      aria-label="Paginação"
    >
      <Button
        variant="subtle"
        disabled={!meta.hasPreviousPage}
        onClick={() => onPage(meta.page - 1)}
      >
        <ChevronLeft size={16} /> Anterior
      </Button>
      <span className="text-sm text-slate-400">
        Página <strong className="text-slate-200">{meta.page}</strong> de{" "}
        {Math.max(meta.totalPages, 1)}
      </span>
      <Button variant="subtle" disabled={!meta.hasNextPage} onClick={() => onPage(meta.page + 1)}>
        Próxima <ChevronRight size={16} />
      </Button>
    </nav>
  );
}
