import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  // The page only ever runs in WebView2, which updates itself with Edge.
  build: { target: 'chrome120', modulePreload: false },
});
