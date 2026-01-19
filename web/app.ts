import { mount } from 'svelte';
import App from './App.svelte';

import './app.css';

const app = document.getElementById('app');
if (!app) {
  throw new Error('Root element not found');
}

export default mount(App, { target: app });
