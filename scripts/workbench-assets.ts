#!/usr/bin/env bun
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { promisify } from 'node:util';
import { brotliCompress, constants } from 'node:zlib';

const [phase, output, root, reports] = process.argv.slice(2);
if (!output || !['clean', 'stage', 'finish'].includes(phase) || (phase === 'stage' && (!root || !reports)))
  throw new Error('Usage: workbench-assets.ts clean OUTPUT | stage OUTPUT ROOT REPORTS | finish OUTPUT ROOT');

const assets = path.join(output, 'assets');
const brandNames = ['assets/mark.svg', 'assets/favicon.svg'];
const hashCopy = (name: string, digits: number) => {
  const bytes = fs.readFileSync(path.join(output, name));
  const hash = crypto.createHash('sha256').update(bytes).digest('hex').slice(0, digits);
  const extension = path.extname(name);
  const versioned = name.slice(0, -extension.length) + '.' + hash + extension;
  fs.writeFileSync(path.join(output, versioned), bytes);
  return versioned;
};
const files = () =>
  fs
    .readdirSync(output, { recursive: true, withFileTypes: true })
    .filter(entry => entry.isFile())
    .map(entry => path.relative(output, path.join(entry.parentPath, entry.name)));
const brandRefs = (text: string, brands: Map<string, string>) => {
  for (const [name, versioned] of brands) text = text.replaceAll(name, versioned);
  return text;
};
const versionedBrands = () => new Map(brandNames.map(name => [name, hashCopy(name, 12)]));

if (phase === 'clean') {
  fs.mkdirSync(assets, { recursive: true });
  fs.rmSync(path.join(output, 'chunks'), { recursive: true, force: true });
  for (const [directory, pattern] of [
    [output, /^[a-z][a-z0-9-]*\.[a-f0-9]{16}\.(?:js|css)(?:\.br)?$/u],
    [assets, /^(?:mark|favicon)\.[a-f0-9]{12}\.svg(?:\.br)?$/u],
  ] as const)
    for (const name of fs.readdirSync(directory)) if (pattern.test(name)) fs.unlinkSync(path.join(directory, name));
} else if (phase === 'stage') {
  const app = path.join(root, 'apps/web');
  const source = path.join(root, 'docs/assets');
  const modules = path.join(root, 'node_modules');
  const manifest = JSON.parse(fs.readFileSync(path.join(app, 'workbench-assets.json'), 'utf8')) as {
    publicClientFiles: string[];
    reportPages: string[];
    fonts: string[];
    stylesheets: Record<string, string[]>;
  };
  fs.mkdirSync(reports, { recursive: true });
  for (const [directory, names] of [
    [output, manifest.publicClientFiles],
    [reports, manifest.reportPages],
  ] as const)
    for (const name of names) fs.copyFileSync(path.join(app, 'client', name), path.join(directory, name));
  for (const [name, parts] of Object.entries(manifest.stylesheets))
    fs.writeFileSync(
      path.join(output, name),
      parts.map(part => fs.readFileSync(path.join(app, part), 'utf8')).join('\n'),
    );
  fs.mkdirSync(path.join(assets, 'fonts'), { recursive: true });
  for (const name of manifest.fonts)
    fs.copyFileSync(path.join(source, 'fonts', name), path.join(assets, 'fonts', name));
  for (const name of brandNames) fs.copyFileSync(path.join(source, path.basename(name)), path.join(output, name));
  const brands = versionedBrands();
  for (const name of files().filter(name => name.endsWith('.js'))) {
    const file = path.join(output, name);
    fs.writeFileSync(file, brandRefs(fs.readFileSync(file, 'utf8'), brands));
  }
  const katex = path.join(modules, 'katex/dist');
  fs.cpSync(path.join(katex, 'fonts'), path.join(assets, 'katex/fonts'), { recursive: true });
  fs.copyFileSync(path.join(katex, 'katex.min.css'), path.join(assets, 'katex/katex.min.css'));
  const licenses = path.join(assets, 'licenses');
  fs.mkdirSync(licenses, { recursive: true });
  for (const name of ['diff', 'marked', 'katex'])
    fs.copyFileSync(path.join(modules, name, 'LICENSE'), path.join(licenses, name + '-LICENSE.txt'));
  fs.copyFileSync(path.join(source, 'licenses/gsap-NOTICE.txt'), path.join(licenses, 'gsap-NOTICE.txt'));
  fs.copyFileSync(path.join(root, 'LICENSE'), path.join(output, 'LICENSE.txt'));
} else {
  const brands = versionedBrands();
  const pages = fs.readdirSync(output).filter(name => name.endsWith('.html'));
  const versions = new Map<string, string>();
  for (const page of pages) {
    const file = path.join(output, page);
    const html = fs
      .readFileSync(file, 'utf8')
      .replace(
        /(<(?:script\b[^>]*?\bsrc|link\b[^>]*?\bhref)=")([a-z][a-z0-9-]*\.(?:js|css))"/gu,
        (_match, attribute: string, name: string) => {
          let versioned = versions.get(name);
          if (!versioned) versions.set(name, (versioned = hashCopy(name, 16)));
          return attribute + versioned + '"';
        },
      );
    fs.writeFileSync(file, page === 'explain.html' || page === 'formalization.html' ? html : brandRefs(html, brands));
  }
  const tree = crypto.createHash('sha256');
  for (const name of files().sort())
    if (name !== 'build-info.json' && !name.endsWith('.br'))
      tree
        .update(name)
        .update('\0')
        .update(fs.readFileSync(path.join(output, name)))
        .update('\0');
  const digest = tree.digest('hex');
  const validCommit = (value?: string) => (value && /^[a-f0-9]{40}$/u.test(value) ? value : undefined);
  const frontendCommit = validCommit(process.env.THEOREMOS_SOURCE_COMMIT);
  const harnessCommit = validCommit(process.env.THEOREMOS_HARNESS_COMMIT);
  fs.writeFileSync(
    path.join(output, 'build-info.json'),
    JSON.stringify({
      schema: 'theorem-os.web-build.v1',
      builtAt: new Date().toISOString(),
      digest,
      commit: harnessCommit ?? frontendCommit,
      frontendCommit: harnessCommit ? frontendCommit : undefined,
      modified: process.env.THEOREMOS_FRONTEND_MODIFIED === '1' || undefined,
    }),
  );
  for (const page of pages) {
    const file = path.join(output, page);
    const html = fs.readFileSync(file, 'utf8');
    fs.writeFileSync(file, html.replace('</head>', `<meta name="theoremos-build" content="${digest}"></head>`));
  }
  const compress = promisify(brotliCompress);
  const options = { params: { [constants.BROTLI_PARAM_QUALITY]: 11 } };
  const candidates = files().filter(name => /\.(?:html|js|css|svg|txt)$/u.test(name));
  for (let start = 0; start < candidates.length; start += 4)
    await Promise.all(
      candidates.slice(start, start + 4).map(async name => {
        const file = path.join(output, name);
        const bytes = fs.readFileSync(file);
        if (bytes.length > 1024) fs.writeFileSync(file + '.br', await compress(bytes, options));
      }),
    );
}
