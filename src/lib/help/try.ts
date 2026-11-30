/**
 * "Try it" links in the docs: `[Open the Sites page](pilotlight:go/sites)`. GitHub shows the text
 * as it is; the Help page renders a button that does it. The forms:
 *
 *   go/<view>          open a page of the app
 *   start/<service>    start one service (`start/stack` starts every enabled one)
 *   new-site           open the New site dialog
 *   palette            open the command palette
 *   terminal           open a terminal with the stack on PATH
 *   help/<page>        open another guide (normally a plain .md link does this)
 */
import { api, errorMessage } from '../api';
import { nav, VIEWS, type View } from '../stores/nav.svelte';
import { services } from '../stores/services.svelte';
import { toasts } from '../stores/toasts.svelte';
import { page } from './docs';

const SERVICES = ['apache', 'nginx', 'php-fcgi', 'mysql', 'postgresql', 'mailpit', 'redis', 'memcached', 'stack'];

/** Whether `action` is a form Pilotlight knows (the docs check runs this over every link). */
export function knownTry(action: string): boolean {
  const [verb, arg] = action.split('/', 2);
  switch (verb) {
    case 'go':
      return (VIEWS as readonly string[]).includes(arg ?? '');
    case 'start':
      return SERVICES.includes(arg ?? '');
    case 'help':
      return page(arg ?? '') !== undefined;
    case 'new-site':
    case 'palette':
    case 'terminal':
      return arg === undefined;
    default:
      return false;
  }
}

export async function runTry(action: string): Promise<void> {
  const [verb, arg] = action.split('/', 2);
  try {
    switch (verb) {
      case 'go':
        nav.go(arg as View);
        break;
      case 'start':
        if (arg === 'stack') await services.startAll();
        else if (arg) await services.start(arg);
        break;
      case 'help':
        if (arg) nav.openHelp(arg);
        break;
      case 'new-site':
        nav.go('sites');
        nav.intent = 'new-site';
        break;
      case 'palette':
        nav.paletteOpen = true;
        break;
      case 'terminal':
        await api.openTerminal();
        break;
    }
  } catch (e) {
    toasts.push('error', errorMessage(e));
  }
}
