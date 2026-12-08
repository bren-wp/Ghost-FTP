// Ghost FTP by Brendigo
interface Gate {
  active: number;
  queue: Array<() => void>;
}

/** Per-connection admission with deterministic idle cleanup. */
export class PreviewSlots {
  private readonly gates = new Map<string, Gate>();

  constructor(private readonly limit: number) {
    if (!Number.isSafeInteger(limit) || limit < 1) {
      throw new Error("Invalid preview concurrency");
    }
  }

  get sessionCount(): number {
    return this.gates.size;
  }

  acquire(sessionId: string, signal?: AbortSignal): Promise<() => void> {
    if (signal?.aborted) {
      return Promise.reject(new DOMException("aborted", "AbortError"));
    }
    let gate = this.gates.get(sessionId);
    if (!gate) {
      gate = { active: 0, queue: [] };
      this.gates.set(sessionId, gate);
    }
    const g = gate;
    const cleanup = () => {
      if (g.active === 0 && g.queue.length === 0 && this.gates.get(sessionId) === g) {
        this.gates.delete(sessionId);
      }
    };
    return new Promise((resolve, reject) => {
      const start = () => {
        g.active++;
        let released = false;
        resolve(() => {
          if (released) return;
          released = true;
          g.active--;
          g.queue.shift()?.();
          cleanup();
        });
      };
      if (g.active < this.limit) {
        start();
        return;
      }
      const runQueued = () => {
        signal?.removeEventListener("abort", onAbort);
        start();
      };
      const onAbort = () => {
        const i = g.queue.indexOf(runQueued);
        if (i >= 0) g.queue.splice(i, 1);
        cleanup();
        reject(new DOMException("aborted", "AbortError"));
      };
      g.queue.push(runQueued);
      signal?.addEventListener("abort", onAbort, { once: true });
    });
  }
}
