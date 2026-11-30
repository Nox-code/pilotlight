/**
 * The getting-started checklist (Dashboard card and the top of Help). Every item is worked out from
 * the app's own state, so it ticks itself as you go; nothing is stored but "dismissed" and "has
 * opened the palette" (webview localStorage).
 */
import { api } from '../api';
import { php } from '../stores/php.svelte';
import { services } from '../stores/services.svelte';
import { sites } from '../stores/sites.svelte';
import type { AppConfig } from '../types';

const DISMISSED = 'pilotlight.checklist.dismissed';
const PALETTE = 'pilotlight.checklist.palette';

export interface ChecklistItem {
  id: string;
  title: string;
  hint: string;
  done: boolean;
  /** A `pilotlight:` try action (see try.ts) that gets you there. */
  action: string;
  actionLabel: string;
}

const installed = (names: string[]) => services.list.some((s) => names.includes(s.name) && s.version !== null);
const running = (names: string[]) => services.statuses.some((s) => names.includes(s.name) && (s.state === 'running' || s.state === 'external'));

class ChecklistStore {
  config = $state<AppConfig | null>(null);
  dismissed = $state(localStorage.getItem(DISMISSED) === '1');
  usedPalette = $state(localStorage.getItem(PALETTE) === '1');

  get items(): ChecklistItem[] {
    const st = sites.state;
    return [
      {
        id: 'root',
        title: 'Choose a stack folder',
        hint: 'Where PHP, the servers and your sites live.',
        done: this.config?.rootValid ?? false,
        action: 'go/setup',
        actionLabel: 'Open Setup',
      },
      {
        id: 'php',
        title: 'Install PHP',
        hint: 'Pick a version on Setup. You can add more later.',
        done: (php.state?.versions.length ?? 0) > 0,
        action: 'go/setup',
        actionLabel: 'Open Setup',
      },
      {
        id: 'servers',
        title: 'Install a web server and a database',
        hint: 'Apache or Nginx, plus MariaDB, MySQL or PostgreSQL.',
        done: installed(['apache', 'nginx']) && installed(['mysql', 'postgresql']),
        action: 'go/setup',
        actionLabel: 'Open Setup',
      },
      {
        id: 'running',
        title: 'Start the stack',
        hint: 'One click starts every enabled service.',
        done: running(['apache', 'nginx']) && running(['mysql', 'postgresql']),
        action: 'start/stack',
        actionLabel: 'Start all',
      },
      {
        id: 'site',
        title: 'Create your first site',
        hint: 'Or drop an existing project into the sites folder.',
        done: (st?.sites.length ?? 0) > 0,
        action: 'new-site',
        actionLabel: 'New site',
      },
      {
        id: 'https',
        title: 'Turn on HTTPS',
        hint: 'Trusted certificates for every .test site.',
        done: !!st?.https && st.caTrusted === true,
        action: 'go/sites',
        actionLabel: 'Open Sites',
      },
      {
        id: 'palette',
        title: 'Open the command palette',
        hint: 'Ctrl K finds any page, action or help topic.',
        done: this.usedPalette,
        action: 'palette',
        actionLabel: 'Try it',
      },
    ];
  }

  get doneCount(): number {
    return this.items.filter((i) => i.done).length;
  }

  get complete(): boolean {
    return this.items.every((i) => i.done);
  }

  /** Loads what the items read (each store only if nobody has yet). */
  async refresh(): Promise<void> {
    const jobs: Promise<unknown>[] = [api.getConfig().then((c) => (this.config = c)).catch(() => {})];
    if (!services.loaded) jobs.push(services.refresh());
    if (php.state === null) jobs.push(php.refresh());
    jobs.push(sites.refresh());
    await Promise.allSettled(jobs);
  }

  markPalette(): void {
    if (this.usedPalette) return;
    this.usedPalette = true;
    localStorage.setItem(PALETTE, '1');
  }

  dismiss(): void {
    this.dismissed = true;
    localStorage.setItem(DISMISSED, '1');
  }

  restore(): void {
    this.dismissed = false;
    localStorage.removeItem(DISMISSED);
  }
}

export const checklist = new ChecklistStore();
