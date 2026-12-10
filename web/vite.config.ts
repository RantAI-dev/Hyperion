import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const api = process.env.HYPERION_API_URL ?? "http://localhost:8080";

export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: { "/v1": api, "/otlp": api, "/health": api, "/ready": api },
  },
  build: { outDir: "dist", sourcemap: true },
});
