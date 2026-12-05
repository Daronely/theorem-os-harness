import fs from 'node:fs/promises';
import { setFormalizationQuoteRuntime, setRichProseRuntime } from '../../apps/web/client/explainText';
import type { ExplanationLeanConstructor } from '../../apps/web/client/explainLeanRuntime';

const glue = new URL('../../out/web/browser/workbench.js', import.meta.url);
const wasm = await fs.readFile(new URL('workbench_bg.wasm', glue)).catch(() => {
  throw new Error('Run bun run build:web before testing the Rust prose reader.');
});
const runtime: Parameters<typeof setFormalizationQuoteRuntime>[0] &
  Parameters<typeof setRichProseRuntime>[0] & {
    initSync(options: { module: Uint8Array }): void;
    ExplanationLean: ExplanationLeanConstructor;
  } = await import(/* @vite-ignore */ glue.href);
runtime.initSync({ module: wasm });
setFormalizationQuoteRuntime(runtime);
setRichProseRuntime(runtime);
export const { ExplanationLean } = runtime;
