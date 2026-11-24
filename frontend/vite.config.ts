import { defineConfig, loadEnv } from 'vite';
import react from '@vitejs/plugin-react';
import { fileURLToPath } from 'node:url';

export default defineConfig(({ mode }) => {
  const root = fileURLToPath(new URL('.', import.meta.url));
  const env = loadEnv(mode, root, 'DESIGNCRAFT_');
  const proxy = Object.fromEntries(
    ['/api', '/renders', '/healthz'].map((path) => [
      path,
      {
        target:
          process.env.DESIGNCRAFT_API_URL || env.DESIGNCRAFT_API_URL || 'http://127.0.0.1:8000',
        changeOrigin: true,
      },
    ]),
  );
  return {
    plugins: [react()],
    cacheDir: '../tmp/vite',
    build: { outDir: '../tmp/web-dist', emptyOutDir: true },
    server: {
      port: 5173,
      strictPort: true,
      proxy,
      fs: { allow: [root] },
    },
    preview: { port: 4173, strictPort: true, proxy },
  };
});
