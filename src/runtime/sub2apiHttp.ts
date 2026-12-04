import { nativeProcess } from '../math/nativeProcess';

export type RelayRequestInit = RequestInit & {
  body: string;
  headers: Record<string, string>;
  signal: AbortSignal;
  timeout: false;
};
export type RelayFetch = (endpoint: string, init: RelayRequestInit) => Promise<Response>;

/** The Rust exchange fixes the host and route. The port comes from the trusted gateway profile. */
export function sub2apiHttp(port: number): RelayFetch {
  return async (_endpoint, { headers, body, signal }) => {
    signal.throwIfAborted();
    const exchange = new nativeProcess!.Sub2ApiExchange();
    const cancel = () => exchange.cancel();
    const close = () => {
      signal.removeEventListener('abort', cancel);
      cancel();
    };
    signal.addEventListener('abort', cancel, { once: true });
    try {
      const { status, contentType } = await exchange.start(
        port,
        headers.Authorization.slice('Bearer '.length),
        headers.Accept === 'text/event-stream',
        body,
      );
      signal.throwIfAborted();
      const init = { status, headers: { 'Content-Type': contentType } };
      if ([204, 205, 304].includes(status)) {
        close();
        return new Response(null, init);
      }
      const stream = new ReadableStream<Uint8Array>(
        {
          async pull(controller) {
            try {
              const chunk = await exchange.read();
              signal.throwIfAborted();
              if (chunk == null) {
                close();
                controller.close();
              } else {
                controller.enqueue(chunk);
              }
            } catch (cause) {
              close();
              controller.error(cause);
            }
          },
          cancel: close,
        },
        { highWaterMark: 0 },
      );
      return new Response(stream, init);
    } catch (cause) {
      close();
      throw cause;
    }
  };
}
