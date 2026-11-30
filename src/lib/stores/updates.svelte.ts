/**
 * In-app updates: whether a newer Pilotlight is on GitHub, and installing it (see `updater.rs`).
 * With `prefs.checkForUpdates` on, it checks a few seconds after start-up and then once a day;
 * Settings can check at any time. Installing always waits for a click.
 */
import { api, errorMessage, on } from '../api';
import type { Prefs, UpdateInfo, UpdateProgress } from '../types';

const FIRST_CHECK_MS = 5_000;
const DAY_MS = 24 * 60 * 60 * 1000;

class Updates {
  /** The newer version, once a check found one. */
  available = $state<UpdateInfo | null>(null);
  /** "Not now" hides the banner for this version until Pilotlight restarts. */
  dismissed = $state<string | null>(null);
  checking = $state(false);
  installing = $state(false);
  progress = $state<UpdateProgress | null>(null);
  /** The last check's or install's failure. */
  error = $state<string | null>(null);
  lastChecked = $state<Date | null>(null);
  /** Whether quitting leaves services running (what the banner says will happen to them). */
  keepServices = $state(false);

  #first: ReturnType<typeof setTimeout> | null = null;
  #daily: ReturnType<typeof setInterval> | null = null;

  get showBanner(): boolean {
    return this.available !== null && this.dismissed !== this.available.version;
  }

  /** Follows the preferences: starts or stops the automatic checks. */
  applyPrefs(prefs: Prefs) {
    this.keepServices = prefs.keepServicesOnExit;
    if (prefs.checkForUpdates && !this.#daily) {
      this.#first = setTimeout(() => void this.check(true), FIRST_CHECK_MS);
      this.#daily = setInterval(() => void this.check(true), DAY_MS);
    } else if (!prefs.checkForUpdates && this.#daily) {
      if (this.#first) clearTimeout(this.#first);
      clearInterval(this.#daily);
      this.#first = this.#daily = null;
    }
  }

  /** Looks for a newer version. `quiet`: an automatic check, so a failure isn't worth reporting. */
  async check(quiet = false): Promise<UpdateInfo | null> {
    if (this.checking || this.installing) return this.available;
    this.checking = true;
    if (!quiet) this.error = null;
    try {
      this.available = await api.checkUpdate();
      this.lastChecked = new Date();
      if (quiet) this.error = null;
    } catch (e) {
      if (!quiet) this.error = errorMessage(e);
    } finally {
      this.checking = false;
    }
    return this.available;
  }

  /** Downloads, verifies and installs the available version. Pilotlight closes and reopens on success. */
  async install() {
    if (!this.available || this.installing) return;
    this.installing = true;
    this.error = null;
    this.progress = null;
    const stop = await on.updateProgress((p) => (this.progress = p));
    try {
      await api.installUpdate(this.available.version);
    } catch (e) {
      this.error = errorMessage(e);
    } finally {
      stop();
      this.installing = false;
      this.progress = null;
    }
  }

  dismiss() {
    if (this.available) this.dismissed = this.available.version;
  }

  /** "Downloading 42%" while an install runs. */
  get status(): string {
    const p = this.progress;
    if (!this.installing) return '';
    if (!p) return 'Starting the download…';
    if (p.total && p.downloaded >= p.total) return 'Checking the signature and installing…';
    return p.total ? `Downloading ${Math.floor((p.downloaded / p.total) * 100)}%` : 'Downloading…';
  }
}

export const updates = new Updates();
