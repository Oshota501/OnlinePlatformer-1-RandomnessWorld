import { defineConfig } from "vite";

// `npm run dev` proxies the API and WebSocket to the Rust server on port 3000.
export default defineConfig({
  server: {
    proxy: {
      "/api": { target: "http://localhost:3000", ws: true },
      "/healthz": "http://localhost:3000",
    },
  },
});
