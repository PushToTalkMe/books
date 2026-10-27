import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

// Set by `tauri android dev` / `tauri ios dev` so the phone can reach the dev server.
const host = process.env.TAURI_DEV_HOST;
const platform = process.env.TAURI_ENV_PLATFORM;
const debug = !!process.env.TAURI_ENV_DEBUG;

export default defineConfig({
  plugins: [react()],
  // Keep Rust errors visible in the terminal.
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: 'ws', host, port: 5174 } : undefined,
    watch: { ignored: ['**/src-tauri/**', '**/legacy/**'] },
  },
  envPrefix: ['VITE_', 'TAURI_ENV_*'],
  build: {
    // WebView2 on Windows is Chromium; Android's System WebView is Chromium too, Safari 13 for other webviews.
    target: platform === 'windows' ? 'chrome105' : ['chrome105', 'safari13'],
    minify: !debug,
    sourcemap: debug,
  },
});
