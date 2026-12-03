#!/usr/bin/env bun
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';
import { build } from 'esbuild';
import { buildWorkbenchClassics } from './build-workbench-classics';
import { bundleSources, scanBundle } from './web-i18n';
import { en } from '../apps/web/i18n/en';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const output = path.join(root, 'out/web');
// Offline report pages that the server must not serve (apps/web/staticReport.ts inlines them into one file).
const reports = path.join(root, 'out/web-report');
const assets = (phase: 'clean' | 'stage' | 'finish') => {
  const args = [phase, output, ...(phase === 'clean' ? [] : [root]), ...(phase === 'stage' ? [reports] : [])];
  const executable = process.env.THEOREMOS_WEB_ASSETS_BIN;
  if (executable) execFileSync(executable, args, { cwd: root, stdio: 'inherit' });
  else
    execFileSync(
      'cargo',
      [
        'run',
        '--quiet',
        '--release',
        '--locked',
        '-p',
        'theoremos-web',
        '--bin',
        'theoremos-web-assets',
        '--',
        ...args,
      ],
      { cwd: root, stdio: 'inherit' },
    );
};
assets('clean');
fs.mkdirSync(reports, { recursive: true });
// Saved mathematical content can choose English independently of the interface. Keep those callers' keys available
// in Chinese pages too; the rest of the English interface is loaded only when the page itself needs it.
const contentKeys = scanBundle(
  bundleSources().filter(file => /\btranslator\s*\(/u.test(fs.readFileSync(file, 'utf8'))),
).keys;
const contentEnglish = Object.fromEntries([...contentKeys.keys()].filter(key => en[key]).map(key => [key, en[key]]));
const bundle = (entries: string[], directory: string, englishOnDemand = false) =>
  build({
    entryPoints: entries.map(entry => path.join(root, `apps/web/client/${entry}.${entry === 'paper' ? 'tsx' : 'ts'}`)),
    outdir: directory,
    chunkNames: 'chunks/[name]-[hash]',
    splitting: englishOnDemand,
    format: englishOnDemand ? 'esm' : 'iife',
    bundle: true,
    minify: true,
    target: 'es2023',
    platform: 'browser',
    legalComments: 'eof',
    logLevel: 'silent',
    plugins: englishOnDemand
      ? [
          {
            name: 'workbench-english-on-demand',
            setup(builder) {
              builder.onResolve({ filter: /^\.\/i18n\/en$/ }, () => ({
                path: 'workbench-english',
                namespace: 'workbench-english',
              }));
              builder.onLoad({ filter: /.*/, namespace: 'workbench-english' }, () => ({
                loader: 'ts',
                resolveDir: root,
                contents: `import { locale } from ${JSON.stringify(path.join(root, 'apps/web/i18nLocale.ts'))};
          export const en = locale === 'en' ? (await import(${JSON.stringify(path.join(root, 'apps/web/i18n/en.ts'))})).en : ${JSON.stringify(contentEnglish)};`,
              }));
            },
          },
        ]
      : [],
    jsx: 'automatic',
    jsxImportSource: 'preact',
  });
// Bundle each online entry individually so dynamic imports stay lazy without creating dozens of shared chunk requests.
for (const entry of ['app', 'login', 'share', 'guide', 'legal', 'formalize', 'research', 'practice', 'community'])
  await bundle([entry], output, true);
// Theme runs before CSS. Theme, explain and math are also inlined in standalone reports.
await bundle(['theme', 'explain', 'math'], output);
await bundle(['formalization'], reports);
await bundle(['paper'], output);
assets('stage');
const classics = await buildWorkbenchClassics(root, output);
assets('finish');
console.log(
  `Built research workbench in out/web, ${classics} shared classic solutions, and report pages in out/web-report`,
);
