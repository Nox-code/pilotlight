export type ToastKind = 'info' | 'success' | 'error';
export interface Toast {
  id: number;
  kind: ToastKind;
  text: string;
}

class ToastStore {
  items = $state<Toast[]>([]);
  #next = 1;

  push(kind: ToastKind, text: string, ttlMs: number = kind === 'error' ? 8000 : 4000): number {
    const id = this.#next++;
    this.items.push({ id, kind, text });
    if (ttlMs > 0) setTimeout(() => this.dismiss(id), ttlMs);
    return id;
  }
  dismiss(id: number): void {
    this.items = this.items.filter((t) => t.id !== id);
  }
}

export const toasts = new ToastStore();
