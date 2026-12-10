// Mechanical architecture rules for the TypeScript packages. Each failure says how to fix it.
import { Glob } from "bun";

const failures: string[] = [];
for await (const path of new Glob("web/src/**/*.{ts,tsx}").scan(".")) {
  const text = await Bun.file(path).text();
  text.split("\n").forEach((line, i) => {
    const spec = line.match(/from\s+["']([^"']+)["']/)?.[1];
    if (!spec) return;
    const where = `${path}:${i + 1}`;
    if (/^web\/src\/(lib|components|styles)\//.test(path) && /features\//.test(spec)) {
      failures.push(
        `${where} imports a feature from shared code. Move the shared piece into web/src/lib or web/src/components.`,
      );
    }
    const slice = path.match(/^web\/src\/features\/([^/]+)\//)?.[1];
    const other =
      spec.match(/features\/([^/"']+)\/(.+)$/) ?? spec.match(/^\.\.\/([^./][^/]*)\/(.+)$/);
    if (slice && other?.[1] && other[1] !== slice && path.split("/").length === 5) {
      failures.push(
        `${where} reaches into feature "${other[1]}" internals. Import from its index.ts instead.`,
      );
    }
  });
}
if (failures.length > 0) {
  console.error(failures.join("\n"));
  console.error(`\nboundaries: ${failures.length} failure(s)`);
  process.exit(1);
}
console.log("boundaries: ok");
