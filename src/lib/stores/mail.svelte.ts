import { api } from '../api';

const POLL_MS = 10_000;

/** Mailpit's unread count for the sidebar badge, polled while the app is open. */
class MailStore {
  unread = $state<number | null>(null);

  async refresh(): Promise<void> {
    try {
      this.unread = await api.mailUnread();
    } catch {
      this.unread = null;
    }
  }

  /** Starts polling; returns the stop function. */
  start(): () => void {
    void this.refresh();
    const t = setInterval(() => void this.refresh(), POLL_MS);
    return () => clearInterval(t);
  }
}

export const mail = new MailStore();
