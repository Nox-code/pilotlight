import type { UnlistenFn } from '@tauri-apps/api/event';
import { api, errorMessage, isBusyError, on } from '../api';
import type { CmdError, PhpProgress, PhpState, PhpStep, PhpSwitchReport } from '../types';
import { toasts } from './toasts.svelte';

export const PHP_STEPS: readonly { step: PhpStep; label: string }[] = [
  { step: 'stopping', label: 'Stop services' },
  { step: 'killing', label: 'Close leftover processes' },
  { step: 'path', label: 'Update PATH' },
  { step: 'hooks', label: 'Rewrite Apache hooks' },
  { step: 'config', label: 'Save selection' },
  { step: 'restarting', label: 'Restart services' },
  { step: 'done', label: 'Done' },
];

/** Reduces "php-8.3.6-nts-Win32-vs16-x64", "8.3.6" or a full path to a comparable "8.3.6". */
function normalise(s: string): string {
  const m = /\d+\.\d+(?:\.\d+)?/.exec(s);
  return (m ? m[0] : s).toLowerCase();
}

/** Human-readable reasons why the PHP sources disagree. Empty when everything is in step. */
export function phpDrift(state: PhpState): string[] {
  const issues: string[] = [];
  const selected = state.versions.find((v) => v.folder === state.selected);
  const want = selected ? normalise(selected.version) : state.selected ? normalise(state.selected) : null;
  if (want === null) return issues;

  if (state.iniVersion !== null && normalise(state.iniVersion) !== want) {
    issues.push(`laragon.ini says ${state.iniVersion}`);
  }
  for (const h of state.hookVersions) {
    if (h.version !== null && normalise(h.version) !== want) issues.push(`${h.file} points at ${h.version}`);
  }
  if (state.pathVersions.length > 1) {
    issues.push(`PATH has ${state.pathVersions.length} PHP entries (${state.pathVersions.join(', ')})`);
  } else {
    const p = state.pathVersions[0];
    if (p !== undefined && normalise(p) !== want) issues.push(`PATH uses ${p}`);
  }
  return issues;
}

class PhpStore {
  state = $state<PhpState | null>(null);
  loading = $state(false);
  loadError = $state<string | null>(null);

  switching = $state(false);
  target = $state<string | null>(null);
  pendingSwitch = $state<string | null>(null);
  step = $state<PhpStep | null>(null);
  detail = $state<string | null>(null);
  report = $state<PhpSwitchReport | null>(null);
  error = $state<CmdError | string | null>(null);

  #unlisten: Promise<UnlistenFn[]> | null = null;

  async refresh(): Promise<void> {
    this.loading = true;
    try {
      this.state = await api.listPhpVersions();
      this.loadError = null;
    } catch (e) {
      this.loadError = errorMessage(e);
    } finally {
      this.loading = false;
    }
  }

  /** Subscribes to php://progress and php://done once. Safe to call repeatedly. */
  init(): void {
    if (this.#unlisten) return;
    this.#unlisten = Promise.all([
      on.phpProgress((p) => this.#onProgress(p)),
      on.phpDone((d) => {
        if (this.switching) {
          // A rejected "busy" attempt is not the outcome of the switch that is in flight.
          if (!d.ok && d.error?.kind === 'busy') return;
          if (d.ok && d.report) this.#finish(d.report, null);
          else this.#finish(null, d.error ?? 'PHP switch failed');
        } else if (!d.ok) {
          // Started elsewhere (tray) and failed without us seeing progress: make it visible.
          const msg = d.error?.message ?? 'PHP switch failed';
          toasts.push(d.error?.kind === 'busy' ? 'info' : 'error', `PHP switch: ${msg}`);
        }
      }),
    ]);
  }

  #onProgress(p: PhpProgress): void {
    if (!this.switching) {
      // Started elsewhere (tray, palette in another window): show it here too.
      this.switching = true;
      this.report = null;
      this.error = null;
    }
    this.step = p.step;
    this.detail = p.detail;
  }

  #finish(report: PhpSwitchReport | null, error: CmdError | string | null): void {
    if (!this.switching) return; // already settled by the other of event / invoke result
    this.switching = false;
    this.report = report;
    this.error = error;
    if (report) {
      this.step = 'done';
      toasts.push('success', `PHP ${report.to} is active. Open a new terminal to see it in php -v.`);
    } else if (error) {
      toasts.push('error', `PHP switch: ${typeof error === 'string' ? error : error.message}`);
    }
    void this.refresh();
  }

  async switchTo(folder: string): Promise<void> {
    if (this.switching) return;
    this.init();
    this.switching = true;
    this.target = folder;
    this.step = 'stopping';
    this.detail = null;
    this.report = null;
    this.error = null;
    try {
      this.#finish(await api.switchPhp(folder), null);
    } catch (e) {
      if (isBusyError(e) && this.switching) {
        // Rejected before it started: nothing of ours is in flight.
        this.switching = false;
        this.target = null;
        this.step = null;
        toasts.push('info', 'PHP switch: another operation is running, try again in a moment');
        return;
      }
      this.#finish(null, errorMessage(e));
    }
  }

  /** Asks for confirmation first (PhpSwitchDialog); the dialog calls switchTo on confirm. */
  requestSwitch(folder: string): void {
    if (this.switching) return;
    this.pendingSwitch = folder;
  }

  dismissResult(): void {
    this.report = null;
    this.error = null;
    this.step = null;
    this.target = null;
  }
}

export const php = new PhpStore();
