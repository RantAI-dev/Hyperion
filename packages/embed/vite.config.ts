import { defineConfig } from "vite";

// One self-contained ES module, served by the Hyperion server at /embed/hyperion.js, so a host page
// needs a single script tag and no bundler.
export default defineConfig({
  build: {
    lib: { entry: "src/index.ts", formats: ["es"], fileName: () => "hyperion.js" },
    target: "es2022",
    sourcemap: true,
  },
});
