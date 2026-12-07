import { expect, it } from 'vitest';
import { responseUsageObserver } from '../src/runtime/formalizationRelay';

const eventByteLimit = 2 * 1024 * 1024;
const progressEvent = 'data: {"type":"response.output_text.delta","delta":"🧮"}';
const terminalEvent =
  'data: {"type":"response.completed","response":{"id":"fixture","usage":{"input_tokens":4,"output_tokens":5,"total_tokens":9}}}';

function observe(chunks: Uint8Array[]) {
  let progress = 0;
  const observer = responseUsageObserver(true, () => progress++);
  for (const chunk of chunks) observer.accept(chunk);
  return { progress, receipt: observer.finish() };
}

it.each(['\r\n', '\n', '\r'])('observes adjacent SSE events at the byte limit with %j line endings', newline => {
  const first = Buffer.from(progressEvent + ' '.repeat(eventByteLimit - Buffer.byteLength(progressEvent)));
  const separator = newline.repeat(2);
  const wire = Buffer.concat([first, Buffer.from(separator + terminalEvent + separator)]);
  const unicodeSplit = first.indexOf('🧮') + 1;
  const separatorSplit = first.length + separator.length - 1;
  for (const parts of [
    [wire],
    [wire.subarray(0, 1), wire.subarray(1)],
    [wire.subarray(0, unicodeSplit), wire.subarray(unicodeSplit, separatorSplit), wire.subarray(separatorSplit)],
  ]) {
    expect(observe(parts)).toMatchObject({ progress: 1, receipt: { complete: true, providerRequestId: 'fixture' } });
  }
});

it('rejects the first byte beyond the SSE limit even beside a complete event in the same chunk', () => {
  const first = Buffer.from(`${progressEvent}\n\n`);
  const unfinished = Buffer.from(`data: ${'x'.repeat(eventByteLimit - 6)}`);
  expect(observe([first, unfinished]).receipt.missingReason).toBe('response-not-terminal');
  for (const parts of [[Buffer.concat([first, unfinished, Buffer.from('x')])], [first, unfinished, Buffer.from('x')]]) {
    expect(observe(parts)).toMatchObject({ progress: 1, receipt: { complete: false, missingReason: 'unknown' } });
  }
});
