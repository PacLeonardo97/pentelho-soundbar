import type { HistoryRecord, HistoryRepository } from "./history-repository.js";

/** New domains can append activities without depending on music, soundboard or video. */
export class HistoryService {
  constructor(
    private readonly repository: HistoryRepository,
    private readonly notify: (type: string, payload: unknown) => void,
  ) {}
  record(input: HistoryRecord) {
    const id = this.repository.record(input);
    this.notify("history.updated", { id });

    return id;
  }
  update(id: number, status: string, error?: string) {
    this.repository.update(id, status, error);
    this.notify("history.updated", { id });
  }
}
