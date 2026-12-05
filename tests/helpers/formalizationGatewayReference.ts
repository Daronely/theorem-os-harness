import net from 'node:net';
import { SUB2API_PROVIDER } from '../../src/runtime/sub2api';

const relayUrl = new URL(SUB2API_PROVIDER.baseUrl);

/** Forward the fixed loopback relay address inside the formalization container. */
export function startGatewayForwarder(
  baseUrl: string,
  listen = { host: relayUrl.hostname, port: Number(relayUrl.port) },
): Promise<net.Server | undefined> {
  const local = relayUrl,
    target = new URL(baseUrl);
  if (
    target.protocol !== 'http:' ||
    target.pathname.replace(/\/$/u, '') !== local.pathname ||
    target.username ||
    target.password ||
    target.search ||
    target.hash
  )
    throw new Error('explanation_provider_unsupported');
  const port = Number(target.port || 80);
  if (target.hostname === listen.host && port === listen.port) return Promise.resolve(undefined);
  const server = net.createServer({ allowHalfOpen: true }, client => {
    const upstream = net.connect({ host: target.hostname, port, allowHalfOpen: true });
    const destroy = () => {
      client.destroy();
      upstream.destroy();
    };
    client.on('error', destroy);
    upstream.on('error', destroy);
    client.on('close', () => upstream.destroy());
    upstream.on('close', () => client.destroy());
    client.pipe(upstream);
    upstream.pipe(client);
  });
  return new Promise((resolve, reject) => {
    server.once('error', () => reject(new Error('explanation_gateway_unavailable')));
    server.listen(listen.port, listen.host, () => resolve(server));
  });
}
