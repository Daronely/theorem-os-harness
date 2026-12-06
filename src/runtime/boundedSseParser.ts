import { createParser, type ParserCallbacks } from 'eventsource-parser';

const CR = 13,
  LF = 10;

/** Limit each pending SSE frame in wire bytes, including line endings within the frame. */
export function createBoundedSseParser(maxEventBytes: number, callbacks: ParserCallbacks) {
  const parser = createParser(callbacks);
  const decoder = new TextDecoder('utf-8', { fatal: true });
  let eventBytes = 0,
    lineEndingBytes = 0,
    lineStarted = false,
    afterCr = false;

  return {
    accept(chunk: Uint8Array): boolean {
      for (let offset = 0; offset < chunk.length; offset += 32 * 1024) {
        const slice = chunk.subarray(offset, offset + 32 * 1024);
        let index = 0;
        for (; index < slice.length; index++) {
          const byte = slice[index];
          if (afterCr && byte === LF) {
            if (lineEndingBytes) lineEndingBytes++;
            afterCr = false;
            continue;
          }
          afterCr = byte === CR;
          if (byte === CR || byte === LF) {
            // A blank line closes the frame. Count the preceding line ending
            // only if the next line belongs to the same frame.
            if (!lineStarted) eventBytes = 0;
            lineEndingBytes = lineStarted ? 1 : 0;
            lineStarted = false;
          } else {
            eventBytes += lineEndingBytes + 1;
            if (eventBytes > maxEventBytes) break;
            lineEndingBytes = 0;
            lineStarted = true;
          }
        }
        parser.feed(decoder.decode(slice.subarray(0, index), { stream: true }));
        if (index < slice.length) return false;
      }
      return true;
    },
    finish() {
      // The SSE parser defers a trailing CR in case the next chunk starts with LF.
      parser.feed(decoder.decode() + (afterCr ? '\n' : ''));
    },
  };
}
