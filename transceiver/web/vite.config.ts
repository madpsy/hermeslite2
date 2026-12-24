import { readFileSync } from 'node:fs';
import { defineConfig, type Plugin } from 'vite';
import react from '@vitejs/plugin-react';

// The iPhone's and iPad's home screen icon, put in the page itself: their Add to Home Screen fetches it apart from
// the page, which fails for a certificate it doesn't know, and on iOS 27 for others too (a letter instead of the icon).
const touchIcon = (): Plugin => ({
  name: 'touch-icon-inline',
  transformIndexHtml: {
    order: 'post',
    handler(html) {
      const link = '<link rel="apple-touch-icon" href="/apple-touch-icon.png" />';
      if (!html.includes(link)) throw new Error(`index.html has no ${link}`);
      const png = readFileSync(new URL('./public/apple-touch-icon.png', import.meta.url)).toString('base64');
      return html.replace(link, `<link rel="apple-touch-icon" sizes="180x180" href="data:image/png;base64,${png}" />`);
    },
  },
});

// In development the server (hl2trx) runs on 8073; Vite proxies the sockets and API to it.
export default defineConfig({
  plugins: [react(), touchIcon()],
  server: {
    port: 5173,
    proxy: {
      '/ws': { target: 'ws://127.0.0.1:8073', ws: true },
      '/api': 'http://127.0.0.1:8073',
    },
  },
  build: { target: 'es2023', sourcemap: true },
});
