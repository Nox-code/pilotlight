import { nav } from './nav.svelte';
import { php } from './php.svelte';
import { profiles } from './profiles.svelte';
import { services } from './services.svelte';

/** True while a stack-wide operation (bulk service action, PHP or profile switch, nuke) is running. */
export const stack = {
  get busy(): boolean {
    return services.busy || php.switching || profiles.switching !== null || nav.nukeRunning;
  },
};
