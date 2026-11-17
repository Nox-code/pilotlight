import { api, errorMessage } from '../api';
import type { ShareInfo, ShareProvider, SharesState } from '../types';
import { toasts } from './toasts.svelte';

/** Sites shared through a tunnel. Polls while a tunnel is starting and has no URL yet. */
class SharesStore {
  state = $state<SharesState | null>(null);
  #timer: ReturnType<typeof setTimeout> | null = null;

  async refresh(): Promise<void> {
    try {
      this.state = await api.listShares();
    } catch {
      // the Sites page shows its own errors; a failed poll just tries again later
    }
    this.#schedule();
  }

  /** Keeps polling while any tunnel is still waiting for its public URL. */
  #schedule(): void {
    if (this.#timer) clearTimeout(this.#timer);
    this.#timer = null;
    const waiting = (this.state?.shares ?? []).some((s) => (s.state === 'starting' || s.state === 'running') && !s.ready && !s.error);
    if (waiting) this.#timer = setTimeout(() => void this.refresh(), 1000);
  }

  of(site: string): ShareInfo | null {
    return this.state?.shares.find((s) => s.site === site) ?? null;
  }

  live(site: string): ShareInfo | null {
    const s = this.of(site);
    return s && (s.state === 'starting' || s.state === 'running') ? s : null;
  }

  async start(site: string, provider: ShareProvider): Promise<boolean> {
    try {
      this.state = await api.startShare(site, provider);
      this.#schedule();
      return true;
    } catch (e) {
      toasts.push('error', `Share: ${errorMessage(e)}`);
      return false;
    }
  }

  async stop(site: string): Promise<void> {
    try {
      this.state = await api.stopShare(site);
    } catch (e) {
      toasts.push('error', `Stop sharing: ${errorMessage(e)}`);
    }
  }
}

export const shares = new SharesStore();
