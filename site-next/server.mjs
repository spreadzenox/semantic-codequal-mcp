// Serves site-next/dist. Only the files found at start are served: a request
// is looked up in that list, never turned into a path.
import {createServer} from 'node:http';
import {readFile, readdir} from 'node:fs/promises';

const root = new URL('./dist/', import.meta.url);
const types = {html: 'text/html', css: 'text/css', js: 'text/javascript', svg: 'image/svg+xml', json: 'application/json', sh: 'text/plain'};
const files = new Map();
for (const entry of await readdir(root, {recursive: true, withFileTypes: true})) {
  if (!entry.isFile()) continue;
  const path = new URL(entry.name, new URL(entry.parentPath.replace(/\/?$/, '/'), 'file://')).pathname;
  const served = path.slice(root.pathname.length - 1);
  const type = types[served.split('.').pop()];
  if (!type) continue;
  files.set(served, [path, type]);
  if (served.endsWith('/index.html')) {
    files.set(served.slice(0, -'index.html'.length), [path, type]);
    if (served !== '/index.html') files.set(served.slice(0, -'/index.html'.length), [path, type]);
  }
}

createServer(async (req, res) => {
  const file = files.get(req.url.split('?')[0]);
  if (!file) return res.writeHead(404).end();
  if (!['GET', 'HEAD'].includes(req.method)) return res.writeHead(405, {Allow: 'GET, HEAD'}).end();
  try {
    const body = await readFile(file[0]);
    res.writeHead(200, {
      'Content-Type': file[1] + '; charset=utf-8',
      'Content-Length': body.length,
      'Cache-Control': 'no-cache',
      'Content-Security-Policy': "default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
      'X-Content-Type-Options': 'nosniff',
      'Referrer-Policy': 'no-referrer'
    }).end(req.method === 'HEAD' ? undefined : body);
  } catch {
    res.writeHead(500).end();
  }
}).listen(Number(process.env.PORT || 18423), '127.0.0.1');
