import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

const apiTarget = process.env.GETWORT_API ?? 'http://127.0.0.1:5178';

export default defineConfig({
  plugins: [react()],
  server: {
    host: true,
    port: Number(process.env.GETWORT_WEB_PORT ?? 5173),
    strictPort: true,
    // The preview proxy serves the app from a dynamic host name.
    allowedHosts: true,
    proxy: {
      '/api': {
        target: apiTarget,
        changeOrigin: false,
      },
    },
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    target: 'es2022',
  },
});
