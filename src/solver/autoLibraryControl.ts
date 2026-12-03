import { spawnSync } from 'node:child_process';

type Phase = 'plan' | 'check' | 'prove' | 'extract' | 'verify' | 'publish';
type Cursor = {
  modules: number;
  maxModules: number;
  status?: 'open' | 'published' | 'none' | 'exhausted';
  rounds: number;
  maxRounds: number;
  phase?: Phase | 'done';
  outcome?: string;
  published: boolean;
};
type Step =
  | { action: 'module' | 'round' }
  | { action: 'finish'; status: 'none' | 'built' | 'exhausted' }
  | { action: 'close'; status: 'published' | 'none' | 'exhausted' }
  | { action: 'execute'; phase: Phase };

export function autoBuildOperation<T>(host: string, directory: string, command: string, input: unknown): T {
  const result = spawnSync(host, ['__auto-library', command, directory], {
    encoding: 'utf8',
    input: JSON.stringify(input),
    maxBuffer: 128 * 1024 * 1024,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(result.stderr.trim() || 'auto_library_host_unavailable');
  return JSON.parse(result.stdout) as T;
}

export function nextAutoBuildStep(cursor: Cursor, directory: string, nativeHost?: string): Step {
  if (nativeHost) return autoBuildOperation(nativeHost, directory, 'next', cursor);
  const finish = (): Step => ({
    action: 'finish',
    status: cursor.published ? 'built' : cursor.status === 'none' ? 'none' : 'exhausted',
  });
  if (!cursor.status || cursor.status === 'published')
    return cursor.modules >= cursor.maxModules ? finish() : { action: 'module' };
  if (cursor.status !== 'open') return finish();
  if (!cursor.phase) return { action: 'round' };
  if (cursor.phase !== 'done') return { action: 'execute', phase: cursor.phase };
  if (cursor.outcome === 'published' || cursor.outcome === 'none') return { action: 'close', status: cursor.outcome };
  return cursor.rounds >= cursor.maxRounds ? { action: 'close', status: 'exhausted' } : { action: 'round' };
}

type Budget = {
  elapsedMs: number;
  used: number | null;
  maxRunSeconds: number;
  maxTotalTokens: number;
  proverSeconds: number;
  proverTokens: number;
};
type Admission = { reason: string | null; seconds: number | null; tokens: number | null };
export function autoBuildAdmission(budget: Budget, directory: string, host?: string): Admission {
  if (host) return autoBuildOperation(host, directory, 'admit', budget);
  const ms = budget.maxRunSeconds ? budget.maxRunSeconds * 1000 - budget.elapsedMs : Infinity;
  const tokens = budget.maxTotalTokens ? (budget.used === null ? 0 : budget.maxTotalTokens - budget.used) : Infinity;
  const seconds = Math.min(budget.proverSeconds || Infinity, Math.floor(ms / 1000));
  const proofTokens = Math.min(budget.proverTokens || Infinity, tokens);
  let reason = null;
  if (ms <= 0) reason = 'auto_library_time_limit';
  else if (tokens <= 0) reason = budget.used === null ? 'auto_library_usage_unavailable' : 'auto_library_token_limit';
  return {
    reason,
    seconds: Number.isFinite(seconds) ? seconds : null,
    tokens: Number.isFinite(proofTokens) ? proofTokens : null,
  };
}
