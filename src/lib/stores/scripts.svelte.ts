import { api, errorMessage } from '../api';
import type { ScriptResult } from '../types';
import { toasts } from './toasts.svelte';

class ScriptsStore {
  running = $state<string | null>(null);
  result = $state<ScriptResult | null>(null);
  open = $state(false);

  async run(name: string): Promise<void> {
    if (this.running) return;
    this.running = name;
    try {
      this.result = await api.runScript(name);
      this.open = true;
    } catch (e) {
      toasts.push('error', `Script ${name}: ${errorMessage(e)}`);
    } finally {
      this.running = null;
    }
  }
}

export const scripts = new ScriptsStore();
