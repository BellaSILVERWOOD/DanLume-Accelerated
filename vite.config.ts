import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import { fileURLToPath } from "node:url";

const ios = process.env.TAURI_ENV_PLATFORM === "ios";
const legacyPdf = fileURLToPath(new URL("./node_modules/pdfjs-dist/legacy/build/", import.meta.url));

// Tauri 开发时前端跑在固定端口，Rust 端 tauri.conf.json 里 devUrl 指的就是它
export default defineConfig({
  plugins: [vue()],
  resolve: {
    alias: ios ? [
      { find: /^pdfjs-dist$/, replacement: legacyPdf + "pdf.mjs" },
      // 让 Vite 转译 worker，并保留导出供不支持模块 worker 的 WebKit 在主线程加载。
      { find: /^pdfjs-dist\/build\/pdf\.worker\.min\.mjs\?url$/, replacement: legacyPdf + "pdf.worker.mjs?worker&url" },
    ] : [],
  },
  worker: ios ? {
    format: "es",
    plugins: () => [{
      name: "preserve-pdf-worker-exports",
      // Vite 的 worker 构建会覆盖 rollupOptions.preserveEntrySignatures，须在 Rollup 收到选项后设置。
      options: options => ({ ...options, preserveEntrySignatures: "strict" }),
    }],
  } : undefined,
  clearScreen: false,
  server: {
    port: 5273,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    target: ios ? "safari13" : "chrome110",
    outDir: "dist",
    emptyOutDir: true,
    sourcemap: false,
    rollupOptions: {
      // 两个页面：主界面 + 看板娘悬浮球小窗（单独 entry，避免 hash 被 asset 协议吞掉）
      input: {
        main: "index.html",
        mascot: "mascot.html",
      },
    },
  },
});
