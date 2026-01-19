import { svelte } from '@sveltejs/vite-plugin-svelte';
import { default as tailwindcss } from '@tailwindcss/vite';
import { defineConfig, type UserConfig } from 'vite';

export default defineConfig({
  build: {
    outDir: '../dist',
  },
  plugins: [tailwindcss(), svelte()],
  root: 'web',
  server: {
    host: true,
  },
}) satisfies UserConfig;
