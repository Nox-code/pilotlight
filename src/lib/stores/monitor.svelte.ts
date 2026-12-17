import type { UnlistenFn } from '@tauri-apps/api/event';
import { on } from '../api';
import type { MonitorTick, ServiceSample } from '../types';

export const SAMPLES = 60;

function push(buf: number[] | undefined, v: number): number[] {
  const next = buf ? [...buf, v] : [v];
  return next.length > SAMPLES ? next.slice(next.length - SAMPLES) : next;
}

class MonitorStore {
  tick = $state.raw<MonitorTick | null>(null);
  cpu = $state.raw<Record<string, number[]>>({});
  mem = $state.raw<Record<string, number[]>>({});
  /** The Monitor's "Not running" list is open; kept here so it survives switching views. */
  showIdle = $state(false);
  #starting: Promise<UnlistenFn> | null = null;

  /** Latest tick, or null before the first one arrives. */
  get latest(): MonitorTick | null {
    return this.tick;
  }

  sampleOf(name: string): ServiceSample | undefined {
    return this.tick?.services.find((s) => s.name === name);
  }

  cpuOf(name: string): number[] {
    return this.cpu[name] ?? [];
  }

  memOf(name: string): number[] {
    return this.mem[name] ?? [];
  }

  #ingest(t: MonitorTick): void {
    const cpu = { ...this.cpu };
    const mem = { ...this.mem };
    for (const s of t.services) {
      cpu[s.name] = push(cpu[s.name], s.cpu);
      mem[s.name] = push(mem[s.name], s.memBytes);
    }
    this.cpu = cpu;
    this.mem = mem;
    this.tick = t;
  }

  /**
   * Subscribes to monitor://tick. Idempotent: repeated calls share one listener.
   * The returned function unsubscribes; views normally leave it running so history persists.
   */
  init(): Promise<UnlistenFn> {
    this.#starting ??= on.monitorTick((t) => this.#ingest(t));
    const p = this.#starting;
    return p.then((unlisten) => () => {
      unlisten();
      if (this.#starting === p) this.#starting = null;
    });
  }
}

export const monitor = new MonitorStore();
