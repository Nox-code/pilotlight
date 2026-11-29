export type ToastKind = 'info' | 'success' | 'error';
export interface Toast {
  id: number;
  kind: ToastKind;
  text: string;
}
/** A toast as kept in the history panel. */
export interface Notice extends Toast {
  /** Unix ms. */
  at: number;
}

const HISTORY_KEY = 'pilotlight.notifications';
const SEEN_KEY = 'pilotlight.notifications.seen';
export const DEFAULT_HISTORY = 200;

function load(): Notice[] {
  try {
    const raw = JSON.parse(localStorage.getItem(HISTORY_KEY) ?? '[]');
    return Array.isArray(raw)
      ? raw.filter((n): n is Notice => typeof n?.id === 'number' && typeof n?.text === 'string' && typeof n?.at === 'number')
      : [];
  } catch {
    return [];
  }
}

class ToastStore {
  /** Toasts on screen now. */
  items = $state<Toast[]>([]);
  /** Every toast, newest first, up to `limit`; survives restarts. */
  history = $state<Notice[]>(load());
  /** How many to keep (Settings, `prefs.notifyHistory`). */
  limit = $state(DEFAULT_HISTORY);
  /** Newest notice id the user has seen in the panel. */
  seenId = $state(Number(localStorage.getItem(SEEN_KEY) ?? 0) || 0);
  panelOpen = $state(false);
  /** The notice the panel scrolls to and highlights. */
  focusId = $state<number | null>(null);
  // past the seen marker too, so ids keep rising after Clear and a restart
  #next = Math.max(0, this.seenId, ...this.history.map((n) => n.id)) + 1;

  /** Notices the user has not seen in the panel. */
  unseen = $derived(this.history.filter((n) => n.id > this.seenId));
  unseenErrors = $derived(this.unseen.filter((n) => n.kind === 'error').length);

  push(kind: ToastKind, text: string, ttlMs: number = kind === 'error' ? 8000 : 4000): number {
    const id = this.#next++;
    this.items.push({ id, kind, text });
    if (this.limit > 0) {
      this.history = [{ id, kind, text, at: Date.now() }, ...this.history].slice(0, this.limit);
      this.#save();
    }
    if (this.panelOpen) this.markSeen();
    if (ttlMs > 0) setTimeout(() => this.dismiss(id), ttlMs);
    return id;
  }
  dismiss(id: number): void {
    this.items = this.items.filter((t) => t.id !== id);
  }

  setLimit(n: number): void {
    this.limit = Math.max(0, Math.floor(n));
    if (this.history.length > this.limit) {
      this.history = this.history.slice(0, this.limit);
      this.#save();
    }
  }
  clear(): void {
    this.history = [];
    this.focusId = null;
    this.#save();
  }

  /** Opens the history panel, optionally on one notice (a clicked toast). */
  open(focus: number | null = null): void {
    this.focusId = focus;
    this.panelOpen = true;
    this.markSeen();
  }
  close(): void {
    this.panelOpen = false;
    this.focusId = null;
  }
  toggle(): void {
    if (this.panelOpen) this.close();
    else this.open();
  }
  markSeen(): void {
    const newest = this.history[0]?.id ?? 0;
    if (newest > this.seenId) {
      this.seenId = newest;
      localStorage.setItem(SEEN_KEY, String(newest));
    }
  }

  #save(): void {
    try {
      localStorage.setItem(HISTORY_KEY, JSON.stringify(this.history));
    } catch {
      // storage full or unavailable: the history just doesn't persist
    }
  }
}

export const toasts = new ToastStore();
