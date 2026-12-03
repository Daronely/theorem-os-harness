// Freeze the actual Lean programs used by each released enrichment writer.
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import {
  leanKnowledgeCollectorIdentity,
  type LeanKnowledgeCollectorVersion,
} from '../src/math/leanKnowledgeEnrichment';
const versions = [1, 2, 3].map(n => ('complete-proof-knowledge-collector-v' + n) as LeanKnowledgeCollectorVersion);
const output =
  JSON.stringify(
    Object.fromEntries(versions.map(version => [version, JSON.parse(leanKnowledgeCollectorIdentity(version).source)])),
  ) + '\n';
const file = fileURLToPath(new URL('../rust/library/src/knowledge/enrichment/collectors.json', import.meta.url));
if (process.argv.includes('--check')) {
  if (fs.readFileSync(file, 'utf8') !== output) throw new Error('Regenerate the native knowledge collectors.');
} else fs.writeFileSync(file, output);
