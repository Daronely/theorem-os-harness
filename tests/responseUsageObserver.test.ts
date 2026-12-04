import { describe, expect, it } from 'vitest';
import { responseUsageObserver } from '../src/runtime/formalizationRelay';

// The source entry uses the existing host parser; compare its results to the packaged addon.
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
