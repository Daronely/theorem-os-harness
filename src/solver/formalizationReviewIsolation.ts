import { z } from 'zod';
import { nativeProcess } from '../math/nativeProcess';
import { getLeanTaskEnvironment, type LeanTaskEnvironment } from '../math/leanTaskEnvironment';
import { canonicalMathJson, mathDigest } from '../math/mathRuntimeIo';

/** Match the host sandbox receipt to the actual role payload and pinned environment. */
export function assertFormalizationReviewIsolation(
  receipt: Record<string, unknown> | undefined,
  environment: LeanTaskEnvironment,
  input: string,
  instructions: string,
  schema: string,
  allowedContents: 'complete' | 'sources' = 'complete',
  library?: { digest: string },
) {
  const config = getLeanTaskEnvironment(environment);
  if (nativeProcess)
    return nativeProcess.formalizationReviewIsolation(
      {
        toolchain: config.toolchain,
        dependencyDigest: config.dependencyDigest,
        mathlib: Boolean(config.mathlibRevision),
        allowSourcePackages: allowedContents === 'sources',
        input,
        instructions,
        schema,
        libraryDigest: library?.digest,
      },
      receipt,
    );
  const expected = {
    schema: 'theorem-os.formalization-sandbox.v2',
    backend: 'bwrap',
    workspace: '/workspace',
    profile: '/profile',
    namespaces: ['user', 'mount', 'pid', 'ipc', 'uts', 'net'],
    network: 'role-model-relay-only',
    credentials: 'host-only',
    input: 'read-only',
    canary: 'passed',
    toolchain: config.toolchain,
    environmentDigest: config.dependencyDigest,
    inputSha256: mathDigest(input),
    roleInstructionsSha256: mathDigest(instructions),
    outputSchemaSha256: mathDigest(schema),
  };
  const hash = z.string().regex(/^[a-f0-9]{64}$/u);
  if (
    !receipt ||
    !['sub2api', 'web_provider'].includes(String(receipt.providerId)) ||
    Object.entries(expected).some(
      ([key, value]) => canonicalMathJson(receipt[key] ?? null) !== canonicalMathJson(value),
    ) ||
    ![receipt.executableSha256, receipt.profileDigest].every(value => hash.safeParse(value).success)
  )
    throw new Error('formalization_review_isolation_invalid');
  const packages = z
    .object({
      kind: z.enum(['none', 'sealed']),
      root: z.literal('/opt/lean-packages').optional(),
      identity: z.string().min(1).optional(),
      contents: z.literal('sources').optional(),
    })
    .strict()
    .safeParse(receipt.packages);
  if (
    !packages.success ||
    (config.mathlibRevision &&
      (packages.data.kind !== 'sealed' || packages.data.root !== '/opt/lean-packages' || !packages.data.identity)) ||
    (!config.mathlibRevision && packages.data.kind !== 'none') ||
    (packages.data.contents === 'sources' && (allowedContents !== 'sources' || packages.data.kind !== 'sealed'))
  )
    throw new Error('formalization_review_isolation_invalid');
  if (library) {
    const mounted = z
      .object({ root: z.literal('/opt/theoremos-library'), catalogDigest: hash, buildReceiptSha256: hash })
      .strict()
      .safeParse(receipt.library);
    if (!mounted.success || mounted.data.catalogDigest !== library.digest)
      throw new Error('formalization_review_isolation_invalid');
  } else if (receipt.library !== undefined) throw new Error('formalization_review_isolation_invalid');
}
