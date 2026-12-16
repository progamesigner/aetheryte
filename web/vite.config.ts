import { resolve } from 'node:path';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { default as tailwindcss } from '@tailwindcss/vite';
import { defineConfig, type UserConfig } from 'vite';
import { RECAPTCHA_SITE_KEY } from './src/constants';

export default defineConfig({
  build: {
    emptyOutDir: true,
    outDir: '../dist',
  },
  plugins: [
    tailwindcss(),
    svelte({ configFile: resolve(import.meta.dirname, 'svelte.config.ts') }),
    {
      name: 'inject-recaptcha-site-key',
      transformIndexHtml: (html) =>
        html.replaceAll('%RECAPTCHA_SITE_KEY%', RECAPTCHA_SITE_KEY),
    },
  ],
  root: 'src',
  server: {
    host: true,
  },
}) satisfies UserConfig;
