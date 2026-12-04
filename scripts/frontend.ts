import fs from 'node:fs';
import path from 'node:path';
import { execFileSync, spawnSync } from 'node:child_process';

const root = path.resolve(import.meta.dirname, '..');
const [mode, ...args] = process.argv.slice(2);
if (args[0] === '--') args.shift();
const builds: Record<string, string> = {
  web: 'scripts/build-web.ts',
  site: 'scripts/build-site.ts',
  preview: 'scripts/build-web-preview.ts',
};
if ((!(mode in builds) && mode !== 'run') || (mode === 'run' && !args.length))
  throw new Error('Usage: bun scripts/frontend.ts web|site|preview|run COMMAND [ARG...]');

function execute([command, ...arguments_]: string[]) {
  const result = spawnSync(command, arguments_, {
    cwd: root,
    stdio: 'inherit',
    env: {
      ...process.env,
      THEOREMOS_WEB_ASSETS_BIN: process.env.THEOREMOS_WEB_ASSETS_BIN || path.join(root, 'scripts/workbench-assets.ts'),
    },
  });
  if (result.error) throw result.error;
  process.exitCode = result.status ?? 1;
}

if (process.env.THEOREMOS_FRONTEND_STAGE === '1') {
  execute(mode === 'run' ? args : [process.execPath, builds[mode]!, ...args]);
} else {
  const local = process.env.THEOREMOS_FRONTEND_DIR;
  const checkout = local
    ? path.resolve(local)
    : (() => {
        const revision = fs.readFileSync(path.join(root, 'frontend-revision'), 'utf8').trim();
        if (!/^[0-9a-f]{40}$/u.test(revision)) throw new Error('frontend-revision must contain a full Git SHA.');
        const cache = path.join(root, 'out', '.frontend');
        const cached = path.join(cache, revision);
        if (fs.existsSync(path.join(cached, 'frontend/build.ts'))) return cached;
        fs.mkdirSync(cache, { recursive: true });
        const temporary = fs.mkdtempSync(path.join(cache, 'fetch-'));
        const git = (...arguments_: string[]) => execFileSync('git', arguments_, { cwd: temporary, stdio: 'inherit' });
        try {
          git('init', '--quiet');
          git('remote', 'add', 'origin', 'https://github.com/HuggingMath/TheoremOS.git');
          git('sparse-checkout', 'set', 'frontend');
          git('fetch', '--quiet', '--depth=1', '--filter=blob:none', 'origin', revision);
          git('checkout', '--quiet', '--detach', 'FETCH_HEAD');
          if (!fs.existsSync(path.join(cached, 'frontend/build.ts'))) fs.renameSync(temporary, cached);
        } finally {
          fs.rmSync(temporary, { recursive: true, force: true });
        }
        return cached;
      })();
  const command = mode === 'preview' ? ['run', process.execPath, builds.preview] : [mode, ...args];
  execute([process.execPath, path.join(checkout, 'frontend/build.ts'), root, path.join(root, 'out'), ...command]);
}
