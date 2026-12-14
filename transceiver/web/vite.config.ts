import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// In development the server (hl2trx) runs on 8073; Vite proxies the sockets and API to it.
export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: {
      '/ws': { target: 'ws://127.0.0.1:8073', ws: true },
      '/api': 'http://127.0.0.1:8073',
    },
  },
  build: { target: 'es2023', sourcemap: true },
});
