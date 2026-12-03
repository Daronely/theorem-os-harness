import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { expect, it, vi } from 'vitest';
import { DockerWebRunner } from '../apps/web/runner';

it('compiles the saved TeX files in isolation, preserving PDFs and compiler diagnostics', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-paper-runner-'));
  const fixture = path.join(root, 'docker');
  fs.writeFileSync(
    fixture,
    `#!${process.execPath}
const fs = require('node:fs'), path = require('node:path');
const args = process.argv.slice(2);
fs.appendFileSync(path.join(__dirname, 'calls'),JSON.stringify(args)+'\\n');
async function run() {
  if (args[0] !== 'start') return;
  let text=''; for await(const data of process.stdin) text+=data;
  const {main,template}=JSON.parse(text);
  if(template!=='fixture template') process.exit(1);
  if(main==='broken') console.log(JSON.stringify({ok:false,log:'main.tex:37: bad line\\n! Undefined control sequence.'}));
  else if(main==='invalid') console.log(JSON.stringify({ok:true,pdf:'YWJj'}));
  else if(main==='wait') {fs.writeFileSync(path.join(__dirname,'wait'),'');setInterval(()=>{},1000);}
  else console.log(JSON.stringify({ok:true,pdf:Buffer.from('%PDF-fixture').toString('base64')}));
}
run().catch(()=>process.exit(1));
`,
    { mode: 0o700 },
  );
  vi.stubEnv('PATH', root);
  const controller = new AbortController();
  const runner = new DockerWebRunner({ workerImage: 'offline-worker', texImage: 'offline-tex' });
  const compile = (main: string) => runner.compilePaper!({ template: 'fixture template', main }, controller.signal);
  try {
    await expect(compile('ready')).resolves.toEqual({ pdf: Buffer.from('%PDF-fixture') });
    await expect(compile('broken')).rejects.toMatchObject({
      code: 'paper_pdf_compile_failed',
      file: 'main.tex',
      line: 37,
      detail: 'Undefined control sequence.',
    });
    await expect(compile('invalid')).rejects.toMatchObject({ code: 'paper_pdf_missing_output' });
    const pending = compile('wait').catch(error => error);
    await expect.poll(() => fs.existsSync(path.join(root, 'wait'))).toBe(true);
    controller.abort();
    expect(await pending).toMatchObject({ code: 'paper_pdf_cancelled' });
    const calls = fs
      .readFileSync(path.join(root, 'calls'), 'utf8')
      .trim()
      .split('\n')
      .map(line => JSON.parse(line) as string[]);
    expect(calls.map(args => args[0])).toEqual(Array.from({ length: 4 }, () => ['create', 'start', 'rm']).flat());
    for (const args of calls.filter(args => args[0] === 'create')) {
      expect(args).toEqual(expect.arrayContaining(['--network=none', '--read-only', '10001:10001', 'offline-tex']));
      expect(args.at(-1)).toContain('-no-shell-escape');
      expect(args.join(' ')).not.toContain('fixture template');
    }
  } finally {
    controller.abort();
    vi.unstubAllEnvs();
    fs.rmSync(root, { recursive: true, force: true });
  }
});
