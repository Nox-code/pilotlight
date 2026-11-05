import { mount } from 'svelte';
import './app.css';
import App from './App.svelte';
import { applyTheme, cachedTheme } from './lib/themes';

applyTheme(cachedTheme());

const target = document.getElementById('app');
if (!target) throw new Error('Missing #app mount point');

export default mount(App, { target });
