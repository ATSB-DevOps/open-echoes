import { createHash } from 'node:crypto';
import react from '@vitejs/plugin-react';
import { defineConfig, type Plugin } from 'vite';

/**
 * Writes sw.js with the list of files this build made. It keeps the shell only: never anything under /api, so no
 * customer content is ever stored by it. The version changes with the files, which drops the old copy.
 */
function shellWorker(): Plugin {
  return {
    name: 'echoes-shell-worker', apply: 'build',
    generateBundle(_o, bundle) {
      const files = Object.keys(bundle).filter((f) => /\.(js|css)$/.test(f) || (/latin-wght-normal.*\.woff2$/.test(f) && !f.includes('tamil')));
      const shell = ['/', '/icon.svg', '/icon-192.png', '/manifest.webmanifest', ...files.map((f) => '/' + f)];
      const version = createHash('sha256').update(shell.join()).digest('hex').slice(0, 12);
      this.emitFile({ type: 'asset', fileName: 'sw.js', source: `const CACHE = 'echoes-shell-${version}';
const SHELL = ${JSON.stringify(shell)};
self.addEventListener('install', (e) => e.waitUntil(caches.open(CACHE).then((c) => c.addAll(SHELL)).then(() => self.skipWaiting())));
self.addEventListener('activate', (e) => e.waitUntil(caches.keys().then((ks) => Promise.all(ks.filter((k) => k !== CACHE).map((k) => caches.delete(k)))).then(() => self.clients.claim())));
self.addEventListener('fetch', (e) => {
  const u = new URL(e.request.url);
  if (e.request.method !== 'GET' || u.origin !== location.origin || u.pathname.startsWith('/api/') || /^\\/verify(\\/|$)/.test(u.pathname)) return;
  if (e.request.mode === 'navigate') { e.respondWith(fetch(e.request).catch(() => caches.match('/'))); return; }
  if (SHELL.includes(u.pathname)) e.respondWith(caches.match(u.pathname).then((r) => r || fetch(e.request)));
});
` });
    },
  };
}

export default defineConfig({
  plugins: [react(), shellWorker()],
  // Files are never inlined as data: addresses, because the security policy does not allow them.
  build: { target: 'es2023', assetsInlineLimit: 0, sourcemap: false, chunkSizeWarningLimit: 400 },
  server: { port: 8410, strictPort: true, host: '127.0.0.1', proxy: { '/api': { target: process.env.ECHOES_API ?? 'http://127.0.0.1:8411', changeOrigin: false }, '/verify': { target: process.env.ECHOES_API ?? 'http://127.0.0.1:8411', changeOrigin: false } } },
});
