import { api, errorMessage, on } from '../api';
import type { ScheduleDef, SchedulesState } from '../types';
import { toasts } from './toasts.svelte';

/** A blank command schedule (every minute), optionally for a site. */
export function blankSchedule(site: string | null = null): ScheduleDef {
  return { id: '', label: '', site, service: null, run: { kind: 'command', command: '' }, when: { kind: 'cron', expr: '* * * * *' }, paused: false, timeoutSecs: null, catchUp: false };
}

class SchedulesStore {
  state = $state<SchedulesState | null>(null);
  loadError = $state<string | null>(null);
  /** The schedule the editor dialog shows (null: closed). */
  editing = $state<ScheduleDef | null>(null);
  /** Bumped on every change, so open history lists reload. */
  version = $state(0);

  #pending = false;
  #last = 0;

  async refresh(): Promise<void> {
    try {
      this.state = await api.listSchedules();
      this.loadError = null;
      this.version++;
    } catch (e) {
      this.loadError = errorMessage(e);
    }
  }

  /** At most one refresh a second: an every-second schedule changes twice a second. */
  #soon(): void {
    if (this.#pending) return;
    const wait = Math.max(0, 1000 - (Date.now() - this.#last));
    this.#pending = true;
    setTimeout(() => {
      this.#pending = false;
      this.#last = Date.now();
      void this.refresh();
    }, wait);
  }

  /** App-lifetime listeners: list changes and "started / stopped failing" alerts. */
  async init(): Promise<() => void> {
    const a = await on.schedulesChanged(() => this.#soon());
    const b = await on.scheduleAlert((p) => toasts.push(p.ok ? 'success' : 'error', `Schedule: ${p.message}`));
    void this.refresh();
    return () => {
      a();
      b();
    };
  }

  forSite(site: string) {
    return (this.state?.schedules ?? []).filter((s) => s.def.site === site);
  }

  edit(def: ScheduleDef): void {
    this.editing = structuredClone($state.snapshot(def) as ScheduleDef);
  }

  async #do(what: string, fn: () => Promise<SchedulesState>, done?: string): Promise<boolean> {
    try {
      this.state = await fn();
      this.version++;
      if (done) toasts.push('success', done);
      return true;
    } catch (e) {
      toasts.push('error', `${what}: ${errorMessage(e)}`);
      return false;
    }
  }

  save(def: ScheduleDef): Promise<boolean> {
    return this.#do('Save schedule', () => api.saveSchedule(def), def.id ? `Saved ${def.label}` : `Scheduled ${def.label || 'it'}`);
  }
  runNow(id: string, label: string): Promise<boolean> {
    return this.#do(`Run ${label}`, () => api.runScheduleNow(id), `${label} is running`);
  }
  setPaused(id: string, label: string, paused: boolean): Promise<boolean> {
    return this.#do(label, () => api.setSchedulePaused(id, paused), paused ? `${label} is paused` : `${label} is on again`);
  }
  remove(id: string, label: string): Promise<boolean> {
    return this.#do(`Delete ${label}`, () => api.deleteSchedule(id), `Deleted ${label}`);
  }
  async cancel(id: string): Promise<void> {
    await api.cancelScheduleRun(id);
  }
}

export const schedules = new SchedulesStore();
