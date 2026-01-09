import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig, type UserConfig } from 'vite';

export default defineConfig({
  build: {
    outDir: '../dist',
  },
  plugins: [svelte()],
  root: 'web',
  server: {
    host: true,
  },
}) satisfies UserConfig;
