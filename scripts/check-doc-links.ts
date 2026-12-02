import fs from 'node:fs';
import path from 'node:path';
import { marked } from 'marked';

// Current user and contributor entry points. Historical evidence keeps its original paths.
const guides = [
  'README.md',
  'README.zh-CN.md',
  'CONTRIBUTING.md',
  'CONTRIBUTING.zh-CN.md',
  'SECURITY.md',
  'docs/README.md',
  'docs/usage.md',
  'docs/web-workbench.md',
  'docs/solver-modules.md',
  'examples/README.md',
  'examples/getting-started/README.md',
  'examples/getting-started/README.en.md',
  'examples/dimitrov/README.md',
];
const requested = process.argv.slice(2);
const pages = requested.length ? requested : guides;
let checked = 0;
for (const page of pages) {
  const tokens = marked.lexer(fs.readFileSync(page, 'utf8'));
  marked.walkTokens(tokens, token => {
    if (token.type !== 'link' && token.type !== 'image') return;
    if (/^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(token.href)) return;
    const file = token.href.split(/[?#]/, 1)[0];
    if (!file) return;
    checked++;
    if (!fs.existsSync(path.resolve(path.dirname(page), decodeURIComponent(file)))) {
      console.error(`${page}: missing link target: ${token.href}`);
      process.exitCode = 1;
    }
  });
}
console.log(`Checked ${checked} local Markdown file references in ${pages.length} guides.`);
