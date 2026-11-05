import { api, errorMessage, isBusyError, isCmdError } from '../api';
import type { SitesState } from '../types';
import { services } from './services.svelte';
import { toasts } from './toasts.svelte';

class SitesStore {
  state = $state<SitesState | null>(null);
  loadError = $state<string | null>(null);
  applying = $state(false);

  /** Changes waiting for Apply (vhost files plus hosts entries). */
  get pendingCount(): number {
    const s = this.state;
    return s ? s.pending + s.hostsMissing.length + (s.include && !s.include.included && s.sites.length ? 1 : 0) : 0;
  }

  async refresh(): Promise<void> {
    try {
      this.state = await api.listSites();
      this.loadError = null;
    } catch (e) {
      this.loadError = errorMessage(e);
    }
  }

  async apply(): Promise<void> {
    if (this.applying) return;
    this.applying = true;
    try {
      const r = await api.applySites();
      this.state = r.state;
      const done: string[] = [];
      if (r.written || r.removed) done.push(`${r.written + r.removed} vhost file${r.written + r.removed === 1 ? '' : 's'} updated`);
      if (r.hostsUpdated) done.push('hosts file updated');
      if (r.apacheRestarted) done.push('Apache restarted');
      if (done.length) toasts.push('success', `Sites: ${done.join(', ')}`);
      else if (!r.warnings.length) toasts.push('info', 'Sites were already up to date');
      for (const w of r.warnings) toasts.push('error', `Sites: ${w}`);
      void services.refresh();
    } catch (e) {
      if (isBusyError(e)) toasts.push('info', 'Sites: another operation is running, try again in a moment');
      else toasts.push(isCmdError(e) && e.kind === 'cancelled' ? 'info' : 'error', `Sites: ${errorMessage(e)}`);
    } finally {
      this.applying = false;
    }
  }
}

export const sites = new SitesStore();
