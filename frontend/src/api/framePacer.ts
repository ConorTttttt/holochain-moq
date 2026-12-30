/**
 * Holds decoded video frames until the sound has caught up with them.
 *
 * A `VideoFrame` keeps decoder memory, so few are held, none for long, and every one is closed.
 */

const MAX_HELD_FRAMES = 6;

interface HeldFrame<F> {
  frame: F;
  dueMs: number;
}

export class FramePacer<F extends { close(): void }> {
  private held: HeldFrame<F>[] = [];
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly paint: (frame: F) => void,
    private readonly onDropped: () => void,
    private readonly now: () => number = () => performance.now()
  ) {}

  /** Paint `frame` after `holdMs`; at once if that is 0. Frames are painted in the order given. */
  push(frame: F, holdMs: number): void {
    const dueMs = this.now() + holdMs;
    // The clock moved: an older frame must not appear after this one.
    while (this.held.length > 0 && this.held[this.held.length - 1].dueMs >= dueMs) {
      this.drop(this.held.pop()!);
    }
    this.held.push({ frame, dueMs });
    if (this.held.length > MAX_HELD_FRAMES) this.paintHead();
    this.paintDue();
  }

  clear(): void {
    clearTimeout(this.timer);
    this.timer = undefined;
    for (const held of this.held.splice(0)) this.drop(held);
  }

  private paintDue(): void {
    clearTimeout(this.timer);
    this.timer = undefined;
    const now = this.now();
    // After a late timer several frames can be due: only the newest is worth painting.
    while (this.held.length > 1 && this.held[1].dueMs <= now) this.drop(this.held.shift()!);
    if (this.held.length > 0 && this.held[0].dueMs <= now) this.paintHead();
    if (this.held.length > 0) {
      this.timer = setTimeout(() => this.paintDue(), Math.ceil(this.held[0].dueMs - now));
    }
  }

  private paintHead(): void {
    const { frame } = this.held.shift()!;
    try {
      this.paint(frame);
    } finally {
      frame.close();
    }
  }

  private drop(held: HeldFrame<F>): void {
    held.frame.close();
    this.onDropped();
  }
}
