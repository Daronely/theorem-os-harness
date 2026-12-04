import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';

/** The private pipe stays open so cancellation or a lost workbench also ends the Rust operation. */
export async function nativeDockerOperation(
  host: string,
  operation: 'precheck' | 'command' | 'inspect' | 'formalize' | 'explain' | 'paper',
  request: unknown,
  signal?: AbortSignal,
  stream?: { onLine(line: string): void; cancelled: string },
): Promise<unknown> {
  signal?.throwIfAborted();
  const child = spawn(host, [operation], { stdio: ['pipe', 'pipe', 'ignore'] });
  child.stdin.on('error', () => {});
  const closed = new Promise<number | null>(resolve => child.once('close', resolve));
  let failure: Error | undefined;
  child.once('error', () => {
    failure = new Error('无法启动 Rust 作业执行器。');
  });
  const control = (word: string) => {
    if (child.stdin.writable) child.stdin.write(word + '\n');
  };
  const cancel = () => control('cancel');
  signal?.addEventListener('abort', cancel, { once: true });
  let value: unknown;
  let attached = false;
  let deadline: ReturnType<typeof setTimeout> | undefined;
  try {
    const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
    child.stdin.write(JSON.stringify(request) + '\n');
    for await (const line of lines) {
      const packet = JSON.parse(line);
      if (packet.kind === 'created' && child.stdin.writable)
        child.stdin.write(signal?.aborted ? 'cancel\n' : 'start\n');
      else if (packet.kind === 'attached' && stream) {
        attached = true;
        if (packet.timeoutMs > 0) deadline = setTimeout(() => control('timeout'), packet.timeoutMs);
      } else if (packet.kind === 'worker' && stream && !signal?.aborted && typeof packet.line === 'string')
        stream.onLine(packet.line);
      else if (packet.kind === 'failure') failure = new Error(packet.message);
      else if (packet.kind === 'value') value = packet.value;
    }
    const code = await closed;
    if (signal?.aborted && stream && attached) throw new Error(stream.cancelled);
    signal?.throwIfAborted();
    if (failure) throw failure;
    if (code !== 0 || value === undefined) throw new Error('Rust 作业执行器未返回结果。');
    return value;
  } finally {
    clearTimeout(deadline);
    signal?.removeEventListener('abort', cancel);
    child.stdin.end();
    child.stdout.resume();
    await closed;
  }
}
