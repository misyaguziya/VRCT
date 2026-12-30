import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// 1430: VRCT's own dev server is on 1420
export default defineConfig({
    plugins: [react()],
    clearScreen: false,
    server: { port: 1430, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
});
