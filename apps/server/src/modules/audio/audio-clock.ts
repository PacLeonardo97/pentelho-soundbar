/** Paces 20 ms voice frames from the first available PCM frame. */
export class AudioFrameClock {
  private nextAt: number | null = null;

  constructor(
    private readonly now: () => number = Date.now,
    private readonly sleep: (ms: number) => Promise<void> = (ms) =>
      new Promise((resolve) => setTimeout(resolve, ms)),
  ) {}

  async wait() {
    const current = this.now();
    const due = this.nextAt ?? current;
    if (due > current) await this.sleep(due - current);
    this.nextAt = Math.max(due, this.now()) + 20;
  }

  reset() {
    this.nextAt = null;
  }
}
