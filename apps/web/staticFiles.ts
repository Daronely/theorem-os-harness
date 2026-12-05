import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import type http from 'node:http';
import zlib from 'node:zlib';
import { nativeWeb } from './nativeWeb';

/**
 * Built workbench files, read once per change and kept in memory with their compressed forms. Text is sent as Brotli or
 * gzip when the browser accepts it. Assets named by content can be reused until they expire.
 * Other files carry an ETag so the next request can pick up a rebuilt file without a restart.
 */
type Entry = { mtimeMs: number; size: number; etag: string; identity: Buffer; br?: Buffer; gzip?: Buffer };
const compressible = new Set(['.html', '.js', '.css', '.svg', '.txt']);
const versionedEntryFile = /^[a-z][a-z0-9-]*\.[a-f0-9]{16}\.(?:js|css)$/u;
const bundledChunk = /^chunks\/[\w-]+-[A-Z0-9]{8}\.js$/u;
// Quality 9 is within 10% of the maximum here at a fraction of its time; the first request after a rebuild pays it once.
const brotli = { params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 9 } };
const cache = new Map<string, Entry>();

/** The build's `<file>.br`, only when it still decodes to this file; a stale or broken one is ignored. */
function builtBrotli(file: string, identity: Buffer) {
  try {
    const br = fs.readFileSync(`${file}.br`);
    return zlib.brotliDecompressSync(br).equals(identity) ? br : undefined;
  } catch {
    return undefined;
  }
}

function entry(file: string, extension: string): Entry {
  const stat = fs.statSync(file),
    cached = cache.get(file);
  if (cached && cached.mtimeMs === stat.mtimeMs && cached.size === stat.size) return cached;
  const identity = fs.readFileSync(file);
  const fresh: Entry = {
    mtimeMs: stat.mtimeMs,
    size: stat.size,
    identity,
    etag: `"${crypto.createHash('sha256').update(identity).digest('base64url').slice(0, 27)}"`,
  };
  // Tiny files gain nothing from an encoding header.
  if (compressible.has(extension) && identity.length > 1024) {
    fresh.br = builtBrotli(file, identity) ?? zlib.brotliCompressSync(identity, brotli);
    fresh.gzip = zlib.gzipSync(identity, { level: 9 });
  }
  cache.set(file, fresh);
  return fresh;
}

/** Choose `br`, then `gzip`, among codings the request accepts with a non-zero q. */
export function acceptedEncoding(header: string | undefined): 'br' | 'gzip' | undefined {
  const accepted = new Map(
    (header ?? '').split(',').map(part => {
      const [name, ...parameters] = part.trim().toLowerCase().split(';');
      const q = parameters.map(item => item.trim()).find(item => item.startsWith('q='));
      return [name!.trim(), q ? Number(q.slice(2)) : 1] as const;
    }),
  );
  const allowed = (name: string) => (accepted.get(name) ?? accepted.get('*') ?? 0) > 0;
  return allowed('br') ? 'br' : allowed('gzip') ? 'gzip' : undefined;
}

/** `file` has already passed the static root and type checks. */
export function sendStatic(
  request: http.IncomingMessage,
  response: http.ServerResponse,
  file: string,
  extension: string,
  contentType: string,
  relative?: string,
) {
  const item = entry(file, extension);
  const encoding = item.br ? acceptedEncoding(request.headers['accept-encoding']) : undefined;
  // Each encoding is its own representation, so it gets its own validator.
  const etag = encoding ? `${item.etag.slice(0, -1)}-${encoding}"` : item.etag;
  // no-transform keeps proxies from rewriting pages; Cloudflare would otherwise inject an analytics script the CSP blocks.
  const immutable =
    relative &&
    (versionedEntryFile.test(relative) ||
      /^assets\/(?:mark|favicon)\.[a-f0-9]{12}\.svg$/u.test(relative) ||
      bundledChunk.test(relative) ||
      relative.startsWith('assets/katex/'));
  const cacheableAsset = relative?.startsWith('assets/');
  const headers: http.OutgoingHttpHeaders = {
    'Content-Type': contentType,
    ETag: etag,
    'Cache-Control': immutable
      ? 'public, max-age=31536000, immutable, no-transform'
      : cacheableAsset
        ? 'public, max-age=86400, stale-while-revalidate=604800, no-transform'
        : 'no-cache, no-transform',
  };
  if (item.br) headers.Vary = 'Accept-Encoding';
  // Proxies that re-encode weaken the tag; the bytes it names are still the same file.
  const matches = String(request.headers['if-none-match'] ?? '')
    .split(',')
    .some(tag => tag.trim().replace(/^W\//u, '') === etag);
  if (matches) {
    response.writeHead(304, headers);
    response.end();
    return;
  }
  const body = encoding === 'br' ? item.br! : encoding === 'gzip' ? item.gzip! : item.identity;
  if (encoding) headers['Content-Encoding'] = encoding;
  headers['Content-Length'] = body.length;
  response.writeHead(200, headers);
  response.end(request.method === 'HEAD' ? undefined : body);
}

export function createStaticResponder(root: string) {
  const native = nativeWeb();
  if (native) {
    const files = new native.WorkbenchStatic();
    return (request: http.IncomingMessage, response: http.ServerResponse, relative: string) => {
      const reply = files.serve(
        root,
        relative,
        request.headers['accept-encoding'] ?? '',
        String(request.headers['if-none-match'] ?? ''),
        request.method === 'HEAD',
      );
      if (reply.error) return reply.error;
      response.writeHead(reply.status, reply.headers);
      response.end(reply.body);
    };
  }
  return (request: http.IncomingMessage, response: http.ServerResponse, relative: string) => {
    const file = path.resolve(root, relative);
    if (!file.startsWith(root + path.sep) || !fs.existsSync(file) || !fs.lstatSync(file).isFile())
      return '页面不存在，请先运行 bun run build:web。';
    const actual = fs.realpathSync(file);
    const realRoot = fs.realpathSync(root);
    if (!actual.startsWith(realRoot + path.sep)) return '文件不存在。';
    const allowed: Record<string, string> = {
      '.html': 'text/html; charset=utf-8',
      '.js': 'text/javascript; charset=utf-8',
      '.css': 'text/css; charset=utf-8',
      '.svg': 'image/svg+xml',
      '.png': 'image/png',
      '.woff2': 'font/woff2',
      '.txt': 'text/plain; charset=utf-8',
    };
    const extension = path.extname(file);
    const classic =
      file.startsWith(path.join(root, 'classics') + path.sep) &&
      actual.startsWith(path.join(realRoot, 'classics') + path.sep);
    const webAssembly =
      extension === '.wasm' &&
      file.startsWith(path.join(root, 'browser') + path.sep) &&
      actual.startsWith(path.join(realRoot, 'browser') + path.sep);
    const archiveType =
      classic &&
      (extension === '.json'
        ? 'application/json; charset=utf-8'
        : extension === '.lean'
          ? 'text/plain; charset=utf-8'
          : undefined);
    const contentType = allowed[extension] || (webAssembly ? 'application/wasm' : archiveType);
    if (!contentType) return '文件不存在。';
    sendStatic(request, response, file, extension, contentType, path.relative(root, file).split(path.sep).join('/'));
  };
}
