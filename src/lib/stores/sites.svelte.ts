import { api, errorMessage, isBusyError, isCmdError } from '../api';
import type { SitesState, WebServer } from '../types';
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

  /** Pins a site to a PHP folder (null = the stack's PHP). */
  async setPhp(name: string, folder: string | null): Promise<void> {
    try {
      this.state = await api.setSitePhp(name, folder);
      const site = this.state.sites.find((s) => s.name === name);
      toasts.push('success', `${site?.domain ?? name} now uses ${folder ? folder.replace(/^php-([\d.]+).*$/, 'PHP $1') : "the stack's PHP"}`);
      void services.refresh();
    } catch (e) {
      if (isBusyError(e)) toasts.push('info', 'Site PHP: another operation is running, try again in a moment');
      else toasts.push('error', `Site PHP: ${errorMessage(e)}`);
      await this.refresh(); // put the picker back
    }
  }

  /** Serve the sites with Apache or Nginx (stops one, starts the other if it was running). */
  async setWebServer(server: WebServer): Promise<void> {
    if (this.applying || this.state?.webServer === server) return;
    this.applying = true;
    try {
      const r = await api.setWebServer(server);
      this.state = r.state;
      const name = server === 'nginx' ? 'Nginx' : 'Apache';
      if (r.warnings.length) toasts.push('error', `Switched to ${name}, with problems: ${r.warnings.join('; ')}`);
      else toasts.push('success', `Sites are served by ${name}`);
      void services.refresh();
    } catch (e) {
      if (isBusyError(e)) toasts.push('info', 'Web server: another operation is running, try again in a moment');
      else toasts.push('error', `Web server: ${errorMessage(e)}`);
    } finally {
      this.applying = false;
    }
  }

  /** HTTPS on/off. On: Windows may ask to install Pilotlight's certificate. */
  async setHttps(on: boolean): Promise<void> {
    if (this.applying) return;
    this.applying = true;
    try {
      this.state = await api.setSitesHttps(on);
      toasts.push('success', on ? 'HTTPS is on: sites answer on https://' : 'HTTPS is off');
      void services.refresh();
    } catch (e) {
      if (isBusyError(e)) toasts.push('info', 'HTTPS: another operation is running, try again in a moment');
      else toasts.push(isCmdError(e) && e.kind === 'cancelled' ? 'info' : 'error', `HTTPS: ${errorMessage(e)}`);
    } finally {
      this.applying = false;
    }
  }

  async untrust(): Promise<void> {
    try {
      this.state = await api.untrustPilotlightCa();
      toasts.push('success', "Pilotlight's certificate was removed from Windows and HTTPS is off");
    } catch (e) {
      toasts.push('error', `HTTPS: ${errorMessage(e)}`);
    }
  }

  async apply(): Promise<void> {
    if (this.applying) return;
    this.applying = true;
    try {
      const r = await api.applySites();
      this.state = r.state;
      const done: string[] = [];
      if (r.written || r.removed) done.push(`${r.written + r.removed} site file${r.written + r.removed === 1 ? '' : 's'} updated`);
      if (r.hostsUpdated) done.push('hosts file updated');
      if (r.apacheRestarted) done.push(`${this.state?.webServer === 'nginx' ? 'Nginx' : 'Apache'} restarted`);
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
