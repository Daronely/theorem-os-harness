#!/usr/bin/env bun
import fs from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { searchMathRetrievalCorpus, searchMathRetrievalCorpusBatch } from '../../src/math/mathRetrievalCorpus';
import { mathDigest, readMathText } from '../../src/math/mathRuntimeIo';
import { resolveMathematicsRuntimeEnvironment } from '../../src/math/mathRuntimeEnvironment';
import { readMathematicsReceiptSecret } from '../../src/math/receiptAttestation';
import { currentWorkerProject, defaultWorkerWorktree } from '../../src/solver/workerProject';

try {
  const args = process.argv.slice(2);
  if (args[0] === 'search-lean') args.shift();
  const { values } = parseArgs({
    args,
    options: {
      workspace: { type: 'string' },
      corpus: { type: 'string' },
      query: { type: 'string', multiple: true },
      sha256: { type: 'string' },
      limit: { type: 'string', default: '15' },
      goal: { type: 'string' },
      help: { type: 'boolean' },
    },
  });
  if (values.help) {
    console.log(
      'Usage: theorem-os search-lean [--workspace DIR] [--corpus FILE] [--query TEXT ...] [--goal TEXT] [--limit 1..64 --sha256 HASH]\nProvide a query or a Lean goal. Queries use declaration names, theorem aliases, declaration documentation and supported mathematical terms in Chinese or English. A Lean goal (up to 16000 bytes) can find candidates by constants and supported notation in its conclusion. Include local types and hypotheses to improve ranking. Returns names, lines, headers and source variable/open context from verified installed packages. Test each application in Lean. Up to 8 queries share one library scan. Corpus and hash default to the pinned mathematics environment. From a worker worktree, omit --workspace to use its Lean project and look for a default corpus in .lake/retrieval-corpus.json there.',
    );
  } else {
    const env = resolveMathematicsRuntimeEnvironment();
    let workspace = values.workspace;
    let corpus = values.corpus || env.DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS;
    const digest = values.sha256 || env.DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS_SHA256;
    if (workspace === undefined) {
      const worktree = defaultWorkerWorktree();
      if (worktree) {
        workspace = currentWorkerProject(worktree);
        if (values.corpus === undefined && corpus === undefined) {
          const defaultCorpus = path.join(workspace, '.lake/retrieval-corpus.json');
          if (fs.existsSync(defaultCorpus)) corpus = defaultCorpus;
        }
      }
    }
    if (!workspace || !corpus || !(values.query?.length || values.goal)) {
      throw new Error('--workspace, --corpus and at least one --query or --goal are required');
    }
    const queries = values.query ?? [''];
    const text = readMathText(corpus);
    if (digest && mathDigest(text) !== digest) throw new Error('math_corpus_identity_changed');
    const library = JSON.parse(text);
    const secret = ['.js', '.mjs'].includes(path.extname(process.argv[1] ?? ''))
      ? readMathematicsReceiptSecret()
      : undefined;
    const cache = secret
      ? {
          directory: path.join(path.dirname(corpus), 'retrieval-index'),
          implementation: mathDigest(fs.readFileSync(process.argv[1])),
          secret,
        }
      : undefined;
    console.log(
      JSON.stringify(
        queries.length === 1
          ? searchMathRetrievalCorpus(workspace, library, queries[0]!, Number(values.limit), values.goal, cache)
          : searchMathRetrievalCorpusBatch(workspace, library, queries, Number(values.limit), values.goal, cache),
      ),
    );
  }
} catch (error) {
  console.error(error instanceof Error ? error.message : 'math_search_failed');
  process.exitCode = 1;
}
