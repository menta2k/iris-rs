import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import tailwindcss from '@tailwindcss/vite'

// The dev server proxies `/api` to a backend. Default is a local single-node
// backend on :8080; override with IRIS_API_TARGET to point at a cluster (e.g.
// the e2e-cluster haproxy on http://localhost:8091).
const apiTarget = process.env.IRIS_API_TARGET ?? 'http://localhost:8080'

export default defineConfig({
  plugins: [vue(), tailwindcss()],
  server: {
    host: true,
    proxy: { '/api': apiTarget },
  },
})
