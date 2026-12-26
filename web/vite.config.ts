import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

// Development: `npm run dev` proxies the server's routes to a Sideband started with a
// [dev] listener (deploy/sideband.toml.example), which stands in for LoginProxy.
const SIDEBAND = process.env.SIDEBAND ?? 'http://127.0.0.1:8822'

// Pages (GET /login, /c/…, /vault/…) are the client's; these go to the server.
const toServer = { target: SIDEBAND, changeOrigin: false }
const postsOnly = {
  ...toServer,
  bypass: (req: { method?: string }) => (req.method === 'POST' ? undefined : '/index.html'),
}

export default defineConfig({
  plugins: [react()],
  // Sideband serves index.html for every client route and the build's files under /assets/.
  base: '/',
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    // The page's CSP trusts only the nonce'd entry script ('strict-dynamic', D12): no
    // un-nonce'd modulepreload links.
    modulePreload: false,
    assetsInlineLimit: 0,
  },
  server: {
    // As the server says of the service worker (D35).
    headers: { 'Service-Worker-Allowed': '/' },
    proxy: {
      '/api': toServer,
      // This Sideband's own name and icon (D39).
      '/assets/sideband.webmanifest': toServer,
      '/assets/app-icon.png': toServer,
      '/files': toServer,
      '/uploads': toServer,
      '/login': postsOnly,
      '/logout': postsOnly,
    },
  },
})
