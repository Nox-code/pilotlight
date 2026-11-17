import { api, errorMessage, isBusyError, on } from '../api';
import type { ProfileReport, ProfilesState } from '../types';
import { php } from './php.svelte';
import { services } from './services.svelte';
import { shares } from './shares.svelte';
import { sites } from './sites.svelte';
import { toasts } from './toasts.svelte';

/** `8.4.27` out of `php-8.4.27-nts-Win32-vs17-x64` (else the folder). */
export function shortVersion(folder: string): string {
  return /\d+\.\d+(?:\.\d+)?/.exec(folder)?.[0] ?? folder;
}

/** Saved stack setups, the dialog that manages them, and switching. */
class ProfilesStore {
  state = $state<ProfilesState | null>(null);
  loadError = $state<string | null>(null);
  dialogOpen = $state(false);
  /** Bumped when the dialog opens and its fresh list arrived (the save form seeds from it). */
  opened = $state(0);
  /** Name of the profile being switched to (null: none). */
  switching = $state<string | null>(null);

  async refresh(): Promise<void> {
    try {
      this.state = await api.listProfiles();
      this.loadError = null;
    } catch (e) {
      this.loadError = errorMessage(e);
    }
  }

  get active(): string | null {
    return this.state?.profiles.find((p) => p.active)?.profile.name ?? null;
  }

  async open(): Promise<void> {
    this.dialogOpen = true;
    await this.refresh();
    this.opened++;
  }

  /** Label of a start key or version key, for messages. */
  label(key: string): string {
    return this.state?.startable.find((s) => s.key === key)?.label ?? this.state?.labels[key] ?? key;
  }

  /** One success toast (what changed, what started) and one for the warnings. */
  #report(r: ProfileReport): void {
    const changed = r.changes.map((c) => (c.key === 'webServer' ? `web server ${c.to === 'nginx' ? 'Nginx' : 'Apache'}` : `${c.label} ${shortVersion(c.to)}`));
    const started = r.started.map((k) => this.label(k));
    let msg = `Profile ${r.name} is active`;
    msg += changed.length ? `: ${changed.join(', ')}.` : ' (nothing to change).';
    if (started.length) msg += ` Started ${started.join(', ')}.`;
    if (r.path.length) msg += ` ${r.path.join('; ')}: open a new terminal to use it.`;
    toasts.push('success', msg);
    if (r.warnings.length) toasts.push('info', `Profile ${r.name}: ${r.warnings.join('; ')}`);
  }

  /** Everything a switch can change: services, PHP, sites, shares and this list. */
  async #reloadAll(): Promise<void> {
    void services.refresh();
    void php.refresh();
    void sites.refresh();
    void shares.refresh();
    await this.refresh();
    if (this.dialogOpen) this.opened++; // the save form ticks what runs now
  }

  async apply(id: string): Promise<void> {
    if (this.switching) return;
    const name = this.state?.profiles.find((p) => p.profile.id === id)?.profile.name ?? id;
    this.switching = name;
    try {
      this.#report(await api.applyProfile(id));
    } catch (e) {
      if (isBusyError(e)) toasts.push('info', 'Profile switch: another operation is running, try again in a moment');
      else toasts.push('error', `Profile ${name}: ${errorMessage(e)}`);
    } finally {
      this.switching = null;
      void this.#reloadAll();
    }
  }

  /** App-lifetime listener: switches started from the tray. */
  async init(): Promise<() => void> {
    const off = await on.profileSwitched((d) => {
      if (this.switching) return; // ours: apply() reports it
      if (d.ok && d.report) this.#report(d.report);
      else if (d.error) toasts.push(d.error.kind === 'busy' ? 'info' : 'error', `Profile ${d.name}: ${d.error.message}`);
      void this.#reloadAll();
    });
    void this.refresh();
    return off;
  }
}

export const profiles = new ProfilesStore();
