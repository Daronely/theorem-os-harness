import crypto from 'node:crypto';
import { z } from 'zod';
import { mathDigest } from '../../src/math/mathRuntimeIo';
import { maskLeanCommentsAndStrings } from '../../src/math/leanSyntax';
import { inspectScopedLeanDeclarations } from '../../src/math/leanSource';
import { mathConstructionImports } from '../../src/math/mathConstructionSources';
import { leanDiagnostics, type WebPrecheckRunner } from './precheck';
import { WebStorage, WebStorageError } from './storage';
import { nativeWeb } from './nativeWeb';
import type { WebEnvironment } from './shared';

/**
 * Community open solving: an administrator publishes a frozen Lean goal, signed-in people (or their agents, with a
 * personal token) claim it and submit a proof of `theorem solution : TheoremOSCommunity.T<n>.Goal`. A sandboxed Lean
 * check plus the host axiom query decides acceptance; the first accepted proof takes the points locked at submit time.
 */
export type CommunityActor = { key: string; admin?: boolean };
import type {
  CommunityActivity,
  CommunityBoardRow,
  CommunityOverview,
  CommunityPublicTask,
  CommunitySubmission,
  CommunityTask,
} from './communityTypes';
export type {
  CommunityBoardRow,
  CommunityOverview,
  CommunityPublicTask,
  CommunitySubmission,
  CommunitySubmissionStatus,
  CommunityTask,
  CommunityTaskStatus,
} from './communityTypes';
type Activity = CommunityActivity;
type Profile = { handle: string; createdAt: string; tokenDigest?: string; tokenCreatedAt?: string };
type Claim = { owner: string; claimedAt: string; expiresAt: string };

export { default as communityLimits } from '../../rust/web/community-limits.json';
import communityLimits from '../../rust/web/community-limits.json';
export const communityTokenPattern = /^tosc_[a-f0-9]{64}$/u;
const fail = (status: number, text: string): never => {
  throw new WebStorageError(status, text);
};
const parse = <T extends z.ZodTypeAny>(schema: T, value: unknown, text = '社区请求格式无效。'): z.output<T> => {
  const result = schema.safeParse(value);
  return result.success ? result.data : fail(400, text);
};
const taskId = z.string().regex(/^T[1-9][0-9]{0,5}$/u),
  submissionId = z.string().regex(/^s[0-9a-z]{8,40}$/u);
const label = z
  .string()
  .trim()
  .max(64)
  .regex(/^[^\x00-\x1f\x7f<>]*$/u);
const handle = z
  .string()
  .trim()
  .regex(/^[\p{L}\p{N}_-]{2,24}$/u);
const bytes = (text: string) => Buffer.byteLength(text, 'utf8');

/** Commands that would run code while Lean elaborates, change parsing for the host query, or weaken checking. */
const forbidden =
  /(?<![\p{L}\p{M}\p{N}_'.?!])(#[a-z_]+|run_cmd|run_elab|run_meta|run_tac|elab|elab_rules|macro|macro_rules|syntax|declare_syntax_cat|notation|infix|infixl|infixr|prefix|postfix|initialize|builtin_initialize|unsafe|implemented_by|extern|axiom|native_decide|ofReduceBool|ofNat_native)(?![\p{L}\p{M}\p{N}_'!?])/gu;
const allowedOption =
  /^(?:maxHeartbeats|maxRecDepth|synthInstance\.maxHeartbeats|synthInstance\.maxSize|autoImplicit|relaxedAutoImplicit|linter\.[A-Za-z.]+|exponentiation\.threshold)$/u;

/** Static checks for untrusted Lean text; `allowNamespace` lets the host-built task module open its own namespace. */
export function communityLeanGuard(
  source: string,
  options: { allowedImports: (name: string) => boolean; allowNamespace?: string },
): string | undefined {
  if (/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f\ud800-\udfff]/u.test(source)) return '源码含有不允许的控制字符。';
  const masked = maskLeanCommentsAndStrings(source);
  for (const match of masked.matchAll(forbidden)) {
    return `社区提交不允许使用 ${match[1]}。`;
  }
  if (
    !options.allowNamespace &&
    (/(?<![\p{L}\p{N}_'.])(?:namespace|section)\s+(?:_root_\.)?TheoremOSCommunity/u.test(masked) ||
      inspectScopedLeanDeclarations(source).some(item => item.qualifiedName.split('.').includes('TheoremOSCommunity')))
  )
    return '提交不能声明或进入 TheoremOSCommunity 命名空间；请在顶层写 theorem solution。';
  for (const match of masked.matchAll(/(?<![\p{L}\p{N}_'.])set_option\s+([^\s]+)/gu))
    if (!allowedOption.test(match[1]!)) return `社区提交不允许 set_option ${match[1]}。`;
  for (const name of mathConstructionImports(source))
    if (!options.allowedImports(name)) return `社区提交不允许导入 ${name}。`;
  return undefined;
}
const mathlibImport = (name: string) => name === 'Mathlib' || name.startsWith('Mathlib.');

/** The frozen module a submission imports. The goal is a `Prop` definition so the expected type is one closed constant. */
export function communityTaskModule(id: string, environment: WebEnvironment, prelude: string, statement: string) {
  const module = `TheoremOSCommunity.${id}`;
  const source = [
    ...(environment === 'mathlib' ? ['import Mathlib', ''] : []),
    `namespace ${module}`,
    '',
    ...(prelude.trim() ? [prelude.trim(), ''] : []),
    'def Goal : Prop :=',
    `  ${statement.trim().split('\n').join('\n  ')}`,
    '',
    `end ${module}`,
    '',
  ].join('\n');
  return { module, file: `TheoremOSCommunity/${id}.lean`, source };
}

/** What a submission must look like before it is worth a sandbox run. */
export function communitySubmissionReason(
  task: Pick<CommunityTask, 'module' | 'environment'>,
  source: string,
): string | undefined {
  if (!source.trim()) return '提交内容为空。';
  if (bytes(source) > communityLimits.sourceBytes) return `提交超过 ${communityLimits.sourceBytes / 1024} KiB。`;
  const guard = communityLeanGuard(source, {
    allowedImports: name => name === task.module || (task.environment === 'mathlib' && mathlibImport(name)),
  });
  if (guard) return guard;
  if (!mathConstructionImports(source).includes(task.module)) return `提交必须 import ${task.module}。`;
  const target = inspectScopedLeanDeclarations(source).filter(item => item.qualifiedName === 'solution');
  if (target.length !== 1 || target[0]!.kind !== 'theorem') return '提交必须在顶层恰好声明一个 theorem solution。';
  return undefined;
}

const createTaskInput = z
  .object({
    title: z.string().trim().min(1).max(120),
    description: z.string().max(4_000).default(''),
    environment: z.enum(['standard', 'mathlib']),
    prelude: z.string().max(communityLimits.statementBytes).default(''),
    statement: z.string().min(1).max(communityLimits.statementBytes),
    basePoints: z.number().int().min(1).max(1_000).default(10),
    tags: z
      .array(label.pipe(z.string().min(1)))
      .max(6)
      .default([]),
  })
  .strict();
const submitInput = z
  .object({
    taskId,
    source: z.string().max(communityLimits.sourceBytes * 2),
    model: label.default(''),
    harness: label.default(''),
  })
  .strict();

export class WebCommunity {
  private readonly queue: string[] = [];
  private readonly checking = new Set<string>();
  private sequence = 0;
  private readonly controller = new AbortController();
  private readonly idle = new Set<() => void>();
  constructor(
    private readonly storage: WebStorage,
    private readonly runner?: WebPrecheckRunner,
    private readonly options: { concurrency?: number; now?: () => number; externalWorker?: boolean } = {},
  ) {
    if (options.externalWorker) return;
    // A restart re-checks what was waiting; a check cut off mid-run is simply run again.
    this.write(() => {
      const root = this.storage.root,
        backend = root && nativeWeb();
      if (root && backend) {
        this.queue.length = 0;
        for (const id of backend.pendingCommunitySubmissions(root)) this.queue.push(id);
      } else {
        for (const file of this.storage.listRecords(['community', 'submissions'])) {
          const item = this.storage.getRecord<CommunitySubmission>(['community', 'submissions', file]);
          if (item && (item.status === 'queued' || item.status === 'checking')) this.queue.push(item.id);
        }
        this.queue.sort();
      }
    });
    this.pump();
  }
  /** Read the current records after the HTTP layer has authenticated the actor. */
  readPersistedRoute(path: string, actor?: CommunityActor) {
    if (!this.storage.root) return;
    return nativeWeb()?.readCommunity({
      root: this.storage.root,
      path,
      now: this.now(),
      ...(actor && { actor: actor.key }),
      admin: Boolean(actor?.admin),
      checker: Boolean(this.runner),
      locale: Intl.Collator().resolvedOptions().locale,
      limits: communityLimits,
    });
  }
  private writing = false;
  /** Hold the same record lock as the Rust listener only during synchronous commits. */
  private write<T>(commit: () => T): T {
    if (!this.storage.root || this.writing) return commit();
    const backend = nativeWeb();
    if (!backend) return commit();
    const guard = new backend.CommunityWriteLock(this.storage.root);
    this.writing = true;
    try {
      const recovered = backend.recoverCommunityAdmission(this.storage.root);
      if (
        !this.options.externalWorker &&
        recovered &&
        !this.checking.has(recovered) &&
        !this.queue.includes(recovered)
      ) {
        this.queue.push(recovered);
        queueMicrotask(() => this.pump());
      }
      return commit();
    } finally {
      this.writing = false;
      guard.release();
    }
  }
  private now() {
    return this.options.now?.() ?? Date.now();
  }
  private iso() {
    return new Date(this.now()).toISOString();
  }
  private profile(key: string) {
    return this.storage.getRecord<Profile>(['community', 'profiles', `${key}.json`]);
  }
  private who(key?: string) {
    return key ? (this.profile(key)?.handle ?? '匿名') : undefined;
  }
  private requireProfile(actor: CommunityActor) {
    return this.profile(actor.key) ?? fail(409, '请先设置社区公开名称，排行榜和动态只显示公开名称。');
  }
  private taskPath(id: string) {
    return ['community', 'tasks', id, 'task.json'];
  }
  private readTask(id: string): CommunityTask {
    parse(taskId, id, '题目编号无效。');
    return this.storage.getRecord<CommunityTask>(this.taskPath(id)) ?? fail(404, '社区题目不存在。');
  }
  private tasks(): CommunityTask[] {
    return this.storage
      .listRecords(['community', 'tasks'])
      .filter(id => taskId.safeParse(id).success)
      .map(id => this.storage.getRecord<CommunityTask>(this.taskPath(id)))
      .filter((item): item is CommunityTask => Boolean(item))
      .sort((a, b) => Number(a.id.slice(1)) - Number(b.id.slice(1)));
  }
  private claims(id: string): Claim[] {
    const now = this.now();
    return this.storage
      .listRecords(['community', 'tasks', id, 'claims'])
      .map(file => this.storage.getRecord<Claim>(['community', 'tasks', id, 'claims', file]))
      .filter((item): item is Claim => Boolean(item && Date.parse(item.expiresAt) > now));
  }
  private submissionRecord(id: string) {
    return (
      this.storage.getRecord<CommunitySubmission>(['community', 'submissions', `${id}.json`]) ??
      fail(404, '提交不存在。')
    );
  }
  private ownSubmissions(key: string): CommunitySubmission[] {
    return this.storage
      .listRecords(['community', 'people', key, 'submissions'])
      .map(file => this.storage.getRecord<CommunitySubmission>(['community', 'submissions', file]))
      .filter((item): item is CommunitySubmission => Boolean(item))
      .sort((a, b) => b.id.localeCompare(a.id));
  }
  private activityFile() {
    return `${String(this.now()).padStart(15, '0')}-${String(this.sequence++).padStart(8, '0')}-${crypto.randomBytes(4).toString('hex')}.json`;
  }
  private log(entry: Omit<Activity, 'at'>) {
    this.storage.saveRecord(['community', 'activity', this.activityFile()], {
      at: this.iso(),
      ...entry,
    } satisfies Activity);
    const files = this.storage.listRecords(['community', 'activity']);
    for (const file of files.slice(0, Math.max(0, files.length - communityLimits.activityKept)))
      this.storage.deleteRecord(['community', 'activity', file]);
  }
  /** Points grow while a task stays open; a submission locks the value it would earn at the moment it was sent. */
  points(task: Pick<CommunityTask, 'basePoints' | 'openedAt'>, at = this.now()) {
    return (
      task.basePoints +
      Math.floor(Math.max(0, at - Date.parse(task.openedAt)) / 1000 / communityLimits.pointsIntervalSeconds)
    );
  }
  private publicTask(task: CommunityTask): CommunityPublicTask {
    const { solvedBy, solution, ...rest } = task;
    return {
      ...rest,
      currentPoints: task.status === 'open' ? this.points(task) : (task.points ?? 0),
      claims: this.claims(task.id).length,
      ...(solvedBy ? { solver: this.who(solvedBy) } : {}),
      ...(solution ? { solutionId: solution } : {}),
    };
  }
  overview(): CommunityOverview {
    const tasks = this.tasks(),
      solved = tasks.filter(task => task.status === 'solved');
    const weekStart = this.now() - 7 * 86_400_000,
      week = solved.filter(task => task.solvedAt && Date.parse(task.solvedAt) > weekStart);
    const board = (pick: (task: CommunityTask) => string | undefined, from = solved) => {
      const rows = new Map<string, CommunityBoardRow>();
      for (const task of from) {
        const picked = pick(task) ?? ''; // the blank key keeps a self-reported name that reads like the placeholder in its own row
        const row =
          rows.get(picked) ??
          (picked
            ? { name: picked, points: 0, solved: 0 }
            : { name: '未填写', points: 0, solved: 0, unnamed: true as const });
        row.points += task.points ?? 0;
        row.solved++;
        rows.set(picked, row);
      }
      return [...rows.values()]
        .sort((a, b) => b.points - a.points || b.solved - a.solved || a.name.localeCompare(b.name))
        .slice(0, 50);
    };
    const working = new Set(
      tasks.filter(task => task.status === 'open').flatMap(task => this.claims(task.id).map(claim => claim.owner)),
    ).size;
    const activity = this.storage
      .listRecords(['community', 'activity'])
      .slice(-communityLimits.activityShown)
      .reverse()
      .map(file => this.storage.getRecord<Activity>(['community', 'activity', file]))
      .filter((item): item is Activity => Boolean(item))
      .map(({ owner, ...item }) => ({ ...item, ...(owner ? { who: this.who(owner) } : {}) }));
    return {
      tasks: tasks.filter(task => task.status !== 'withdrawn').map(task => this.publicTask(task)),
      people: board(task => this.who(task.solvedBy)),
      models: board(task => task.model),
      harnesses: board(task => task.harness),
      activity,
      week: {
        people: board(task => this.who(task.solvedBy), week),
        models: board(task => task.model, week),
        harnesses: board(task => task.harness, week),
      },
      totals: {
        tasks: tasks.filter(task => task.status !== 'withdrawn').length,
        open: tasks.filter(task => task.status === 'open').length,
        solved: solved.length,
        submissions: tasks.reduce((sum, task) => sum + task.submissions, 0),
        people: new Set(solved.map(task => task.solvedBy)).size,
        working,
      },
      checker: Boolean(this.runner),
    };
  }
  task(id: string) {
    const task = this.readTask(id);
    if (task.status === 'withdrawn') fail(404, '社区题目不存在。');
    const submissions = this.storage
      .listRecords(['community', 'tasks', id, 'submissions'])
      .map(file => this.storage.getRecord<CommunitySubmission>(['community', 'submissions', file]))
      .filter((item): item is CommunitySubmission => Boolean(item))
      .sort((a, b) => b.id.localeCompare(a.id))
      .slice(0, 100)
      .map(({ owner, source: _source, ...item }) => ({ ...item, who: this.who(owner) }));
    const solution = task.solution ? this.submissionRecord(task.solution) : undefined;
    return {
      task: this.publicTask(task),
      claimants: this.claims(id).map(claim => ({
        who: this.who(claim.owner),
        claimedAt: claim.claimedAt,
        expiresAt: claim.expiresAt,
      })),
      submissions,
      ...(solution
        ? {
            solution: {
              id: solution.id,
              who: this.who(solution.owner),
              source: solution.source,
              model: solution.model,
              harness: solution.harness,
            },
          }
        : {}),
    };
  }
  /** Anyone may read an accepted proof; other sources stay with their author. */
  submission(actor: CommunityActor | undefined, id: string) {
    parse(submissionId, id, '提交编号无效。');
    const item = this.submissionRecord(id),
      mine = actor?.key === item.owner;
    if (!mine && item.status !== 'accepted') fail(404, '提交不存在。');
    const { owner, ...rest } = item;
    return { submission: { ...rest, who: this.who(owner), mine } };
  }
  me(actor: CommunityActor) {
    const profile = this.profile(actor.key),
      now = this.now();
    const claims = this.tasks().flatMap(task =>
      this.claims(task.id)
        .filter(claim => claim.owner === actor.key)
        .map(claim => ({ taskId: task.id, title: task.title, claimedAt: claim.claimedAt, expiresAt: claim.expiresAt })),
    );
    const recent = this.ownSubmissions(actor.key).filter(item => Date.parse(item.submittedAt) > now - 3_600_000).length;
    return {
      profile: profile
        ? {
            handle: profile.handle,
            token: Boolean(profile.tokenDigest),
            ...(profile.tokenCreatedAt ? { tokenCreatedAt: profile.tokenCreatedAt } : {}),
          }
        : null,
      admin: Boolean(actor.admin),
      claims,
      submissions: this.ownSubmissions(actor.key)
        .slice(0, 50)
        .map(({ owner: _owner, ...item }) => item),
      limits: { ...communityLimits, submissionsLeft: Math.max(0, communityLimits.submissionsPerHour - recent) },
    };
  }
  setProfile(actor: CommunityActor, raw: unknown) {
    return this.write(() => {
      const name = parse(z.object({ handle }).strict(), raw, '名称需为 2–24 个字母、数字、下划线或连字符。').handle;
      const previous = this.profile(actor.key),
        slot = (value: string) => ['community', 'handles', `${mathDigest(value.normalize('NFKC').toLowerCase())}.json`];
      if (previous?.handle === name) return this.me(actor);
      if (!this.storage.createRecord(slot(name), { owner: actor.key })) {
        if (this.storage.getRecord<{ owner: string }>(slot(name))?.owner !== actor.key) fail(409, '这个名称已被使用。');
      }
      if (previous && slot(previous.handle)[2] !== slot(name)[2]) this.storage.deleteRecord(slot(previous.handle));
      this.storage.saveRecord(['community', 'profiles', `${actor.key}.json`], {
        ...previous,
        handle: name,
        createdAt: previous?.createdAt ?? this.iso(),
      } satisfies Profile);
      return this.me(actor);
    });
  }
  /** A personal agent token, shown once. Only its digest is stored; issuing a new one revokes the previous. */
  issueToken(actor: CommunityActor) {
    return this.write(() => {
      const profile = this.requireProfile(actor),
        token = `tosc_${crypto.randomBytes(32).toString('hex')}`,
        digest = mathDigest(token);
      if (profile.tokenDigest) this.storage.deleteRecord(['community', 'tokens', `${profile.tokenDigest}.json`]);
      this.storage.saveRecord(['community', 'tokens', `${digest}.json`], { owner: actor.key });
      this.storage.saveRecord(['community', 'profiles', `${actor.key}.json`], {
        ...profile,
        tokenDigest: digest,
        tokenCreatedAt: this.iso(),
      } satisfies Profile);
      return { token };
    });
  }
  revokeToken(actor: CommunityActor) {
    return this.write(() => {
      const profile = this.requireProfile(actor);
      if (profile.tokenDigest) this.storage.deleteRecord(['community', 'tokens', `${profile.tokenDigest}.json`]);
      const { tokenDigest: _digest, tokenCreatedAt: _created, ...rest } = profile;
      this.storage.saveRecord(['community', 'profiles', `${actor.key}.json`], rest satisfies Profile);
      return this.me(actor);
    });
  }
  actorForToken(token: string): CommunityActor | undefined {
    if (!communityTokenPattern.test(token)) return undefined;
    const digest = mathDigest(token),
      saved = this.storage.getRecord<{ owner: string }>(['community', 'tokens', `${digest}.json`]);
    return saved && this.profile(saved.owner)?.tokenDigest === digest ? { key: saved.owner } : undefined;
  }
  /** The checker only sees the frozen task source. Publication and account state belong to the caller. */
  async reviewTask(id: string, environment: WebEnvironment, prelude: string, statement: string) {
    for (const part of [prelude, statement]) {
      const reason =
        communityLeanGuard(part, { allowedImports: () => false, allowNamespace: 'task' }) ??
        (mathConstructionImports(part).length ||
        /(?<![\p{L}\p{N}_'.])(?:import|namespace|end)\s/u.test(maskLeanCommentsAndStrings(part))
          ? '前置定义和陈述里不能写 import、namespace 或 end。'
          : undefined);
      if (reason) fail(400, reason);
    }
    const built = communityTaskModule(id, environment, prelude, statement);
    if (this.runner) {
      const result = await this.runner(
        { environment, source: built.source, sourceFile: built.file },
        this.controller.signal,
      );
      const diagnostics = leanDiagnostics(result.output);
      if (result.timedOut || result.exitCode !== 0 || diagnostics.errors || diagnostics.sorries)
        fail(
          400,
          `题目模块没有通过编译：${diagnostics.diagnostics.find(item => item.severity === 'error')?.message ?? (result.timedOut ? '编译超时。' : '含 sorry 或编译失败。')}`,
        );
    }
    return built;
  }
  reviewSubmission(task: Pick<CommunityTask, 'module' | 'environment'>, source: string) {
    if (!this.runner) fail(503, '证明校验服务暂不可用。');
    const reason = communitySubmissionReason(task, source);
    if (reason) fail(400, reason);
  }
  /** Publishing compiles the frozen module once, so a task that cannot even state its goal never opens. */
  async createTask(actor: CommunityActor, raw: unknown) {
    if (!actor.admin) fail(403, '只有管理员可以发布社区题目。');
    const input = parse(createTaskInput, raw, '题目字段无效。');
    const root = this.storage.root,
      backend = root && nativeWeb();
    const id =
      root && backend
        ? this.write(() => backend.nextCommunityTask(root))
        : `T${
            this.storage
              .listRecords(['community', 'tasks'])
              .reduce((max, id) => (taskId.safeParse(id).success ? Math.max(max, Number(id.slice(1))) : max), 0) + 1
          }`;
    const built = await this.reviewTask(id, input.environment, input.prelude, input.statement);
    const task: CommunityTask = {
      id,
      title: input.title,
      description: input.description,
      environment: input.environment,
      prelude: input.prelude,
      statement: input.statement,
      ...built,
      basePoints: input.basePoints,
      openedAt: this.iso(),
      status: 'open',
      tags: input.tags,
      submissions: 0,
    };
    return this.write(() => {
      if (root && backend) {
        const result = backend.publishCommunityTask(root, Boolean(actor.admin), task, this.activityFile());
        if ('error' in result) fail(result.status, result.error);
      } else {
        if (!this.storage.createRecord(this.taskPath(id), task)) fail(409, '题目编号冲突，请重试。');
        this.log({ kind: 'published', taskId: id });
      }
      return { task: this.publicTask(task) };
    });
  }
  withdrawTask(actor: CommunityActor, id: string) {
    return this.write(() => {
      if (!actor.admin) fail(403, '只有管理员可以撤下社区题目。');
      const task = this.readTask(id);
      if (task.status !== 'open') fail(409, '只能撤下仍在开放的题目。');
      this.storage.saveRecord(this.taskPath(id), { ...task, status: 'withdrawn' } satisfies CommunityTask);
      return { ok: true };
    });
  }
  /** Claims are not exclusive: they tell others who is working, expire on their own and can be renewed. */
  claim(actor: CommunityActor, id: string) {
    return this.write(() => {
      this.requireProfile(actor);
      const task = this.readTask(id);
      if (task.status !== 'open') fail(409, '这道题已经关闭。');
      const held = this.tasks().filter(
        item => item.id !== id && this.claims(item.id).some(claim => claim.owner === actor.key),
      ).length;
      if (held >= communityLimits.claimsPerPerson)
        fail(429, `最多同时认领 ${communityLimits.claimsPerPerson} 道题，请先放弃或完成一道。`);
      const path = ['community', 'tasks', id, 'claims', `${actor.key}.json`],
        renewed = this.storage.getRecord<Claim>(path);
      const claim: Claim = {
        owner: actor.key,
        claimedAt: renewed && Date.parse(renewed.expiresAt) > this.now() ? renewed.claimedAt : this.iso(),
        expiresAt: new Date(this.now() + communityLimits.claimHours * 3_600_000).toISOString(),
      };
      this.storage.saveRecord(path, claim);
      if (!renewed || Date.parse(renewed.expiresAt) <= this.now())
        this.log({ kind: 'claimed', owner: actor.key, taskId: id });
      return this.task(id);
    });
  }
  release(actor: CommunityActor, id: string) {
    return this.write(() => {
      this.readTask(id);
      const path = ['community', 'tasks', id, 'claims', `${actor.key}.json`];
      if (this.storage.getRecord(path)) {
        this.storage.deleteRecord(path);
        this.log({ kind: 'released', owner: actor.key, taskId: id });
      }
      return this.task(id);
    });
  }
  submit(actor: CommunityActor, raw: unknown) {
    const id = this.write(() => {
      this.requireProfile(actor);
      if (!this.runner) fail(503, '证明校验服务暂不可用。');
      const input = parse(submitInput, raw, '提交字段无效。'),
        task = this.readTask(input.taskId);
      if (task.status !== 'open') fail(409, task.status === 'solved' ? '这道题已经有人先解出。' : '这道题已经关闭。');
      const now = this.now(),
        root = this.storage.root,
        backend = root && nativeWeb();
      if (root && backend) {
        const result = backend.enqueueCommunitySubmission(
          root,
          actor.key,
          input,
          now,
          this.activityFile(),
          () => communitySubmissionReason(task, input.source) ?? '',
        );
        return 'error' in result ? fail(result.status, result.error) : result.id;
      }
      const mine = this.ownSubmissions(actor.key);
      if (
        mine.filter(item => item.status === 'queued' || item.status === 'checking').length >=
        communityLimits.pendingPerPerson
      )
        fail(429, `你已有 ${communityLimits.pendingPerPerson} 份提交在等待校验，请等它们出结果。`);
      if (
        mine.filter(item => Date.parse(item.submittedAt) > now - 3_600_000).length >= communityLimits.submissionsPerHour
      )
        fail(429, `每小时最多提交 ${communityLimits.submissionsPerHour} 次。`);
      const reason = communitySubmissionReason(task, input.source);
      if (reason) fail(400, reason);
      const id = `s${now.toString(36).padStart(9, '0')}${crypto.randomBytes(6).toString('hex')}`;
      const item: CommunitySubmission = {
        id,
        taskId: task.id,
        owner: actor.key,
        model: input.model,
        harness: input.harness,
        source: input.source,
        submittedAt: this.iso(),
        points: this.points(task, now),
        status: 'queued',
      };
      this.storage.saveRecord(['community', 'submissions', `${id}.json`], item);
      this.storage.saveRecord(['community', 'tasks', task.id, 'submissions', `${id}.json`], { id });
      this.storage.saveRecord(['community', 'people', actor.key, 'submissions', `${id}.json`], { id });
      this.storage.saveRecord(this.taskPath(task.id), {
        ...task,
        submissions: task.submissions + 1,
      } satisfies CommunityTask);
      this.log({
        kind: 'submitted',
        owner: actor.key,
        taskId: task.id,
        submissionId: id,
        model: item.model || undefined,
        harness: item.harness || undefined,
      });
      return id;
    });
    this.wakeSubmission(id);
    return this.submission(actor, id);
  }
  wakeSubmission(id: string) {
    if (this.checking.has(id) || this.queue.includes(id)) return;
    this.queue.push(id);
    this.pump();
  }
  private pump() {
    while (
      this.runner &&
      !this.options.externalWorker &&
      !this.controller.signal.aborted &&
      this.checking.size < Math.max(1, this.options.concurrency ?? 1) &&
      this.queue.length
    ) {
      const id = this.queue.shift()!;
      this.checking.add(id);
      void this.verify(id)
        .catch(error => console.error('[community_check_failed]', id, error instanceof Error ? error.message : error))
        .finally(() => {
          this.checking.delete(id);
          this.pump();
          if (!this.checking.size && !this.queue.length) for (const done of this.idle) done();
        });
    }
  }
  private save(item: CommunitySubmission) {
    this.storage.saveRecord(['community', 'submissions', `${item.id}.json`], item);
  }
  private nativeVerdict(id: string, passed: boolean, reason?: string) {
    const backend = this.storage.root && nativeWeb();
    if (!backend || !this.storage.root) return false;
    const root = this.storage.root;
    this.write(() => {
      backend.finishCommunitySubmission(root, id, passed, reason?.slice(0, 1500), this.iso(), this.activityFile());
    });
    return true;
  }
  /** Read the frozen inputs. The native worker owns scheduling and every receipt write. */
  async checkPersisted(id: string) {
    const item = this.submissionRecord(id);
    return this.checkProof(this.readTask(item.taskId), item);
  }
  private async checkProof(before: CommunityTask, item: CommunitySubmission) {
    // The static rules are re-applied so a rule tightened after submission still holds for queued work.
    let reason = communitySubmissionReason(before, item.source);
    const result = reason
      ? undefined
      : await this.runner!(
          {
            environment: before.environment,
            source: item.source,
            sourceFile: 'Submission.lean',
            dependencySources: [{ file: before.file, source: before.source }],
            candidateTarget: { name: 'solution', expectedType: `${before.module}.Goal` },
          },
          this.controller.signal,
        ).catch(error => {
          if (this.controller.signal.aborted) throw error;
          reason = '校验服务出错，请稍后重新提交。';
          return undefined;
        });
    const diagnostics = result && leanDiagnostics(result.output);
    const passed = Boolean(
      result &&
      !reason &&
      result.exitCode === 0 &&
      !result.timedOut &&
      !diagnostics!.errors &&
      !diagnostics!.sorries &&
      result.checkedTarget === 'solution',
    );
    reason ??= passed
      ? undefined
      : result?.timedOut
        ? '校验超时。'
        : (diagnostics?.diagnostics.find(entry => entry.severity === 'error')?.message ??
          (diagnostics?.sorries ? '证明仍含 sorry。' : '证明没有通过独立校验（类型不符或依赖了不允许的公理）。'));
    return { passed, reason: reason?.slice(0, 1500) };
  }
  private async verify(id: string) {
    const item = this.submissionRecord(id);
    if (item.status !== 'queued' && item.status !== 'checking') return;
    const before = this.readTask(item.taskId);
    if (before.status !== 'open') {
      if (this.nativeVerdict(id, false)) return;
      this.save({ ...item, status: 'late', reason: '校验前这道题已被先解出或关闭。', checkedAt: this.iso() });
      this.log({ kind: 'late', owner: item.owner, taskId: item.taskId, submissionId: id });
      return;
    }
    this.save({ ...item, status: 'checking' });
    const { passed, reason } = await this.checkProof(before, item);
    if (this.nativeVerdict(id, passed, reason)) return;
    this.write(() => {
      const task = this.readTask(item.taskId),
        checkedAt = this.iso();
      if (!passed) {
        this.save({ ...item, status: 'rejected', reason: reason!.slice(0, 1_500), checkedAt });
        this.log({ kind: 'rejected', owner: item.owner, taskId: item.taskId, submissionId: id });
        return;
      }
      if (task.status !== 'open') {
        this.save({ ...item, status: 'late', reason: '证明通过，但这道题已被先解出。', checkedAt });
        this.log({ kind: 'late', owner: item.owner, taskId: item.taskId, submissionId: id });
        return;
      }
      this.save({ ...item, status: 'accepted', checkedAt });
      this.storage.saveRecord(this.taskPath(task.id), {
        ...task,
        status: 'solved',
        solvedBy: item.owner,
        solvedAt: checkedAt,
        solution: id,
        points: item.points,
        ...(item.model ? { model: item.model } : {}),
        ...(item.harness ? { harness: item.harness } : {}),
      } satisfies CommunityTask);
      for (const file of this.storage.listRecords(['community', 'tasks', task.id, 'claims']))
        this.storage.deleteRecord(['community', 'tasks', task.id, 'claims', file]);
      this.log({
        kind: 'accepted',
        owner: item.owner,
        taskId: item.taskId,
        submissionId: id,
        points: item.points,
        model: item.model || undefined,
        harness: item.harness || undefined,
      });
    });
  }
  /** Resolves once nothing is queued or running; tests and shutdown use it. */
  settled(): Promise<void> {
    if (!this.checking.size && !this.queue.length) return Promise.resolve();
    return new Promise(resolve => {
      const done = () => {
        this.idle.delete(done);
        resolve();
      };
      this.idle.add(done);
    });
  }
  async close() {
    this.queue.length = 0;
    this.controller.abort();
    await this.settled();
  }
}

export type CommunityRouteContext = {
  method: string;
  path: string;
  actor?: CommunityActor;
  viaToken?: boolean;
  body: () => Promise<unknown>;
  writable: boolean;
};
/** `/api/community/*`. Reads are public; writes need a signed-in actor, and an agent token only reaches claim/submit/status. */
export async function handleCommunityRequest(
  community: WebCommunity,
  context: CommunityRouteContext,
): Promise<{ status: number; body: unknown }> {
  const { method, path, actor } = context,
    match = (pattern: RegExp) => pattern.exec(path);
  const signed = () => actor ?? fail(401, '请先登录。');
  const write = () => {
    if (!context.writable) fail(503, '服务正在维护，社区暂不接收修改。');
    return signed();
  };
  const browser = () => {
    if (context.viaToken) fail(403, 'Agent 令牌不能执行这个操作，请在网页上完成。');
    return write();
  };
  let found: RegExpExecArray | null;
  if (method === 'GET') {
    const result = community.readPersistedRoute(path, actor);
    if (result) return result;
  }
  if (method === 'GET' && path === '/api/community/overview') return { status: 200, body: community.overview() };
  if (method === 'GET' && (found = match(/^\/api\/community\/tasks\/([^/]+)$/u)))
    return { status: 200, body: community.task(found[1]!) };
  if (method === 'GET' && (found = match(/^\/api\/community\/submissions\/([^/]+)$/u)))
    return { status: 200, body: community.submission(actor, found[1]!) };
  if (method === 'GET' && path === '/api/community/me') return { status: 200, body: community.me(signed()) };
  if (method === 'POST' && path === '/api/community/profile') {
    const who = browser();
    return { status: 200, body: community.setProfile(who, await context.body()) };
  }
  if (method === 'POST' && path === '/api/community/token') {
    const who = browser();
    await context.body();
    return { status: 200, body: community.issueToken(who) };
  }
  if (method === 'POST' && path === '/api/community/token/revoke') {
    const who = browser();
    await context.body();
    return { status: 200, body: community.revokeToken(who) };
  }
  if (method === 'POST' && path === '/api/community/tasks') {
    const who = browser();
    return { status: 201, body: await community.createTask(who, await context.body()) };
  }
  if (method === 'POST' && (found = match(/^\/api\/community\/tasks\/([^/]+)\/(claim|release|withdraw)$/u))) {
    const who = found[2] === 'withdraw' ? browser() : write();
    await context.body();
    return {
      status: 200,
      body:
        found[2] === 'claim'
          ? community.claim(who, found[1]!)
          : found[2] === 'release'
            ? community.release(who, found[1]!)
            : community.withdrawTask(who, found[1]!),
    };
  }
  if (method === 'POST' && path === '/api/community/submissions') {
    const who = write();
    return { status: 202, body: community.submit(who, await context.body()) };
  }
  return fail(path.startsWith('/api/community/') && ['GET', 'POST'].includes(method) ? 404 : 405, '社区接口不存在。');
}
