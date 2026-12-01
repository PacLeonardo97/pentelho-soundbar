import { performance } from "node:perf_hooks";

const FRAME_MS = 20;
const STALL_RESET_MS = 100;

/** Paces 20 ms voice frames on a drift-free monotonic grid from the first available PCM frame. */
export class AudioFrameClock {
  private nextAt: number | null = null;

  constructor(
    private readonly now: () => number = () => performance.now(),
    private readonly sleep: (ms: number) => Promise<void> = (ms) =>
      new Promise((resolve) => setTimeout(resolve, ms)),
  ) {}

  async wait() {
    const current = this.now();
    const due = this.nextAt ?? current;
    if (due > current) await this.sleep(due - current);

    const after = this.now();
    // Anchor to the ideal 20 ms grid so timer overshoot never accumulates into A/V drift;
    // only re-anchor to wall time after a genuine stall or pause.
    this.nextAt = after - due >= STALL_RESET_MS ? after + FRAME_MS : due + FRAME_MS;
  }

  reset() {
    this.nextAt = null;
  }
}
