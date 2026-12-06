import './helpers/nativeReferenceAddon';
import { describe, expect, it } from 'vitest';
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

describe.skipIf(!process.env.THEOREMOS_TEST_PROCESS_ADDON)('provider receipt compatibility', () => {
  it('matches receipts, progress and terminal boundaries across chunk splits', () => {
    const handle = { exports: {} };
    process.dlopen(handle, process.env.THEOREMOS_TEST_PROCESS_ADDON!);
    const api = handle.exports as NonNullable<typeof import('../src/math/nativeProcess').nativeProcess>;
    const usage = {
      input_tokens: 4,
      output_tokens: 5,
      total_tokens: 9,
      input_tokens_details: { cached_tokens: 2 },
      output_tokens_details: { reasoning_tokens: 1 },
    };
    const response = (fields = {}) => ({ id: '请求-🧮', status: 'completed', usage, ...fields });
    const terminal = (fields = {}) =>
      'data: ' + JSON.stringify({ type: 'response.completed', response: response(fields) }) + '\r\n\r\n';
    const progress = 'data: ' + JSON.stringify({ type: 'response.output_text.delta', delta: '🧮' }) + '\n\n';
    let nested: unknown = null;
    for (let index = 0; index < 190; index++) nested = [nested];
    const bodies: [boolean, Buffer][] = [
      [
        true,
        Buffer.from(
          '\ufeff: heartbeat\r\nid: event\r\nretry: 12\r\n' +
            progress +
            terminal({ output: nested }) +
            'data: [DONE]\n\n',
        ),
      ],
      [true, Buffer.from(progress + terminal() + terminal({ usage: { ...usage, input_tokens: 5, total_tokens: 10 } }))],
      [true, Buffer.from('data: {"type":"response.completed",\rdata: "response":{} }\r\rX: invalid\n\n')],
      [true, Buffer.from('event: response.in_progress\n\ndata: [DONE]\n\n')],
      [true, Buffer.concat([Buffer.from(progress), Buffer.from([0xe2, 0x82])])],
      [true, Buffer.from(terminal({ usage: { ...usage, output_tokens_details: { reasoning_tokens: 6 } } }))],
      [true, Buffer.from(terminal({ usage: null }))],
      [false, Buffer.from(JSON.stringify(response({ output: nested })))],
      [false, Buffer.from('{"status":"failed","usage":{"total_tokens":9,"input_tokens":4,"output_tokens":5}}')],
      [false, Buffer.from(JSON.stringify(response({ usage: { ...usage, total_tokens: 10 } })))],
      [true, Buffer.from('data: ' + 'x'.repeat((2 << 20) + 1))],
      [false, Buffer.from(' '.repeat((2 << 20) + 1))],
    ];
    for (const [streaming, wire] of bodies) {
      for (const size of wire.length > 8192 ? [32768, wire.length] : [1, 7, 79, wire.length]) {
        const observer = new api.ResponseUsageObserver(streaming);
        let hostProgress = 0,
          rustProgress = 0;
        const host = responseUsageObserver(streaming, () => {
          hostProgress++;
        });
        for (let offset = 0; offset < wire.length; offset += size) {
          const chunk = Uint8Array.from(wire.subarray(offset, offset + size));
          host.accept(chunk);
          rustProgress += observer.accept(chunk);
          expect(observer.terminal).toBe(host.terminal);
        }
        expect(rustProgress).toBe(hostProgress);
        const expected = host.finish('request-cancelled');
        expect(observer.finish('request-cancelled')).toEqual(JSON.parse(JSON.stringify(expected)));
      }
    }
  });
});
