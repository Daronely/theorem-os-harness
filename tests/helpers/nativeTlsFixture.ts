import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

/** Generate a local CA and an end-entity certificate for the disposable HTTPS relay. */
export function nativeTlsFixture(directory: string) {
  const cert = path.join(directory, 'cert.pem');
  const key = path.join(directory, 'key.pem');
  const ca = path.join(directory, 'ca.pem');
  const caKey = path.join(directory, 'ca-key.pem');
  const request = path.join(directory, 'server.csr');
  const extensions = path.join(directory, 'server.ext');
  const openssl = (args: string[]) => execFileSync('openssl', args, { stdio: 'pipe' });
  openssl([
    'req',
    '-x509',
    '-newkey',
    'rsa:2048',
    '-nodes',
    '-days',
    '1',
    '-subj',
    '/CN=TheoremOS fixture CA',
    '-keyout',
    caKey,
    '-out',
    ca,
  ]);
  openssl(['req', '-new', '-newkey', 'rsa:2048', '-nodes', '-subj', '/CN=localhost', '-keyout', key, '-out', request]);
  fs.writeFileSync(extensions, 'subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n');
  openssl([
    'x509',
    '-req',
    '-in',
    request,
    '-CA',
    ca,
    '-CAkey',
    caKey,
    '-set_serial',
    '1',
    '-days',
    '1',
    '-extfile',
    extensions,
    '-out',
    cert,
  ]);
  return { cert, key, ca };
}
