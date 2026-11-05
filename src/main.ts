import { mount } from 'svelte';
import './app.css';
import App from './App.svelte';
import { api } from './lib/api';
import { applyTheme, cachedTheme } from './lib/themes';

applyTheme(cachedTheme());

const target = document.getElementById('app');
if (!target) throw new Error('Missing #app mount point');

const app = mount(App, { target });

// The window is created hidden; show it once the themed UI has actually painted (two frames).
requestAnimationFrame(() => requestAnimationFrame(() => void api.frontendReady().catch(() => {})));

export default app;
