import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// The build output (web/dist) is embedded in the Rust executable.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    // In development the page is served by Vite and the API by the Rust server.
    // `secure: false` accepts its self-signed certificate.
    proxy: { "/api": { target: "https://127.0.0.1:8443", secure: false } },
  },
});
