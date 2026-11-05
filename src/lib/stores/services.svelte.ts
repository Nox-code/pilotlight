import type { UnlistenFn } from '@tauri-apps/api/event';
import { api, errorMessage, isBusyError, on } from '../api';
import type { ActionReport, ServiceInfo, ServiceStatus } from '../types';
import { toasts } from './toasts.svelte';

class ServicesStore {
  list = $state<ServiceInfo[]>([]);
  statuses = $state<ServiceStatus[]>([]);
  loaded = $state(false);
  busy = $state(false);

  statusOf(name: string): ServiceStatus | undefined {
    return this.statuses.find((s) => s.name === name);
  }

  // Monotonic counter; pushed events record when they arrived so an older command result never overwrites them.
  #tick = 0;
  #eventAt = new Map<string, number>();

  /** Reloads manifests and statuses. Resolves to false (after toasting) when it failed. */
  async refresh(): Promise<boolean> {
    const started = ++this.#tick;
    try {
      const [list, statuses] = await Promise.all([api.listServices(), api.getStatuses()]);
      this.list = list;
      this.statuses = statuses.map((s) => {
        if ((this.#eventAt.get(s.name) ?? 0) > started) return this.statusOf(s.name) ?? s;
        return s;
      });
      return true;
    } catch (e) {
      toasts.push('error', errorMessage(e));
      return false;
    } finally {
      this.loaded = true;
    }
  }

  #fail(label: string, e: unknown): void {
    if (isBusyError(e)) toasts.push('info', `${label}: another operation is running, try again in a moment`);
    else toasts.push('error', `${label}: ${errorMessage(e)}`);
  }

  async #one(label: string, run: () => Promise<ServiceStatus>): Promise<void> {
    const started = ++this.#tick;
    try {
      const s = await run();
      // A pushed event that arrived while the command ran is newer than its returned status.
      if ((this.#eventAt.get(s.name) ?? 0) < started) this.#merge([s]);
    } catch (e) {
      this.#fail(label, e);
    }
  }

  start(name: string): Promise<void> {
    return this.#one(`Start ${name}`, () => api.startService(name));
  }
  stop(name: string): Promise<void> {
    return this.#one(`Stop ${name}`, () => api.stopService(name));
  }
  restart(name: string): Promise<void> {
    return this.#one(`Restart ${name}`, () => api.restartService(name));
  }

  startAll(): Promise<void> {
    return this.#all('Start all', () => api.startAll());
  }
  stopAll(): Promise<void> {
    return this.#all('Stop all', () => api.stopAll());
  }
  restartAll(): Promise<void> {
    return this.#all('Restart all', () => api.restartAll());
  }

  async #all(label: string, run: () => Promise<ActionReport>): Promise<void> {
    this.busy = true;
    try {
      const report = await run();
      const failed = report.results.filter((r) => !r.ok);
      if (failed.length === 0) toasts.push('success', `${label}: done`);
      for (const f of failed) toasts.push('error', `${label}, ${f.name}: ${f.error?.message ?? 'failed'}`);
    } catch (e) {
      this.#fail(label, e);
    } finally {
      this.busy = false;
      await this.refresh();
    }
  }

  #merge(next: ServiceStatus[]): void {
    const byName = new Map(this.statuses.map((s) => [s.name, s]));
    for (const s of next) byName.set(s.name, s);
    this.statuses = [...byName.values()];
  }

  /** Loads the initial state and subscribes to services://changed. Returns the unsubscribe function. */
  async init(): Promise<UnlistenFn> {
    // Each event is the supervisor's full list of managed services: a service missing from it has
    // been stopped and forgotten, so it must not keep its last state (e.g. "stopping").
    const unlisten = await on.servicesChanged((s) => {
      const at = ++this.#tick;
      for (const x of this.statuses) this.#eventAt.set(x.name, at);
      for (const x of s) this.#eventAt.set(x.name, at);
      this.statuses = s;
    });
    const unlistenCrash = await on.servicesCrashed((list) => {
      for (const c of list) toasts.push('error', `${c.label} stopped unexpectedly${c.error ? `: ${c.error}` : ''}`);
    });
    await this.refresh();
    return () => {
      unlisten();
      unlistenCrash();
    };
  }
}

export const services = new ServicesStore();
