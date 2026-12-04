// Loopback-only release/download/model server for the real Windows updater smoke.
// Never forwards a request or logs model input, credentials, or environment data.
import http from 'node:http';
import fs from 'node:fs';
import assert from 'node:assert/strict';
import crypto from 'node:crypto';

const option = name => {
  const index = process.argv.indexOf(name);
  return index < 0 ? undefined : process.argv[index + 1];
};
const selfTest = process.argv.includes('--self-test');
const version = option('--version') ?? '0.2.0-beta.3';
const name = `swtor-calculator-${version}-windows-x64.zip`;
const archive = option('--archive');
if (!archive && !selfTest) throw new Error('--archive is required');
const bytes = archive ? fs.readFileSync(archive) : Buffer.alloc(4096, 0x45);
const tampered = Buffer.from(bytes);
// The signed ZIP prefix remains intact. Change actual compressed EXE bytes,
// preserving both HTTP Content-Length and the valid ZIP directory/metadata.
let payload = -1;
for (let offset = 0; offset + 30 < bytes.length; offset++) {
  if (bytes.readUInt32LE(offset) !== 0x04034b50) continue;
  const length = bytes.readUInt16LE(offset + 26);
  const extra = bytes.readUInt16LE(offset + 28);
  if (bytes.subarray(offset + 30, offset + 30 + length).toString('utf8') !== 'swtor-calculator.exe') continue;
  payload = offset + 30 + length + extra + 128;
  break;
}
if (payload < 0 && !selfTest) throw new Error('Cannot locate the archive EXE payload for signature rejection case');
tampered[selfTest && payload < 0 ? 128 : payload] ^= 1;
const reply = 'Which SWTOR item or stat would you like to compare for this build?';
const state = { mode: 'cut', requests: [], model_requests: 0, downloads: [] };
const log = event => {
  const row = { at: new Date().toISOString(), ...event };
  state.requests.push(row);
  if (option('--log')) fs.appendFileSync(option('--log'), `${JSON.stringify(row)}\n`);
};
let origin;
const server = http.createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (body, status = 200) => {
    response.writeHead(status, { 'Content-Type': 'application/json; charset=utf-8' });
    response.end(JSON.stringify(body));
  };
  try {
    if (request.method === 'GET' && url.pathname === '/state') return json(state);
    if (request.method === 'POST' && url.pathname === '/mode') {
      let raw = '';
      for await (const chunk of request) raw += chunk;
      const { mode } = JSON.parse(raw);
      assert.ok(['cut', 'tampered', 'good'].includes(mode));
      state.mode = mode;
      log({ event: 'mode', mode });
      return json({ mode });
    }
    if (request.method === 'GET' && url.pathname === '/repos/j2m5/swtor-calculator/releases') {
      assert.equal(request.headers.authorization, undefined, 'Release discovery must not receive Authorization');
      log({ event: 'releases', method: request.method, path: request.url });
      return json([{
        id: 300, tag_name: `v${version}`, name: `Local update smoke ${version}`,
        draft: false, prerelease: true, published_at: '2026-12-01T00:00:00Z',
        html_url: `${origin}/release/${version}`,
        assets: [{ id: 301, name, size: bytes.length, content_type: 'application/zip',
          browser_download_url: `${origin}/downloads/${name}` }],
      }]);
    }
    if (request.method === 'GET' && url.pathname === `/downloads/${name}`) {
      assert.equal(request.headers.authorization, undefined, 'Release download must not receive Authorization');
      const mode = state.mode;
      const body = mode === 'tampered' ? tampered : bytes;
      const download = { mode, advertised_bytes: bytes.length, sent_bytes: 0, finished: false };
      state.downloads.push(download);
      log({ event: 'download', method: request.method, path: url.pathname, mode, advertised_bytes: bytes.length });
      response.writeHead(200, { 'Content-Type': 'application/zip', 'Content-Length': bytes.length });
      if (mode === 'cut') {
        download.sent_bytes = Math.floor(bytes.length / 2);
        response.write(body.subarray(0, download.sent_bytes));
        setTimeout(() => { response.destroy(); log({ event: 'cut', ...download }); }, 150);
      } else {
        download.sent_bytes = body.length;
        response.end(body, () => { download.finished = true; log({ event: 'complete', ...download }); });
      }
      return;
    }
    if (request.method === 'GET' && url.pathname === '/v1/models') {
      return json({ data: [{ id: 'fixture', owned_by: 'local-update-smoke' }] });
    }
    if (request.method === 'POST' && url.pathname === '/v1/chat/completions') {
      let raw = '';
      for await (const chunk of request) raw += chunk;
      const body = JSON.parse(raw);
      assert.equal(body.model, 'fixture');
      assert.equal(body.stream, false);
      state.model_requests++;
      log({ event: 'model', model: body.model });
      return json({ choices: [{ finish_reason: 'stop', message: { role: 'assistant', content: reply } }] });
    }
    log({ event: 'unexpected', method: request.method, path: url.pathname });
    json({ error: 'Unexpected local update fixture route' }, 404);
  } catch (error) {
    log({ event: 'error', error: String(error) });
    json({ error: String(error) }, 400);
  }
});
await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
origin = `http://127.0.0.1:${server.address().port}`;
const ready = { origin, base_url: `${origin}/v1`, state_url: `${origin}/state`,
  mode_url: `${origin}/mode`, version, name, size: bytes.length, reply,
  archive_sha256: crypto.createHash('sha256').update(bytes).digest('hex') };
if (option('--ready')) fs.writeFileSync(option('--ready'), JSON.stringify(ready));

if (selfTest) {
  try {
    const releases = await (await fetch(`${origin}/repos/j2m5/swtor-calculator/releases?per_page=100`)).json();
    assert.equal(releases[0].assets[0].size, bytes.length);
    const url = releases[0].assets[0].browser_download_url;
    await assert.rejects(async () => (await fetch(url)).arrayBuffer());
    for (const mode of ['tampered', 'good']) {
      await fetch(`${origin}/mode`, { method: 'POST', body: JSON.stringify({ mode }) });
      const result = Buffer.from(await (await fetch(url)).arrayBuffer());
      assert.equal(result.length, bytes.length);
      assert.equal(result.equals(bytes), mode === 'good');
    }
    const model = await (await fetch(`${origin}/v1/chat/completions`, { method: 'POST',
      body: JSON.stringify({ model: 'fixture', stream: false }) })).json();
    assert.equal(model.choices[0].message.content, reply);
    assert.equal(state.downloads[0].sent_bytes, Math.floor(bytes.length / 2));
    assert.ok(state.downloads.slice(1).every(row => row.finished));
    process.stdout.write('update-fixture self-test passed: discovery, interrupted transfer, tamper, exact retry, model\n');
  } finally {
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  }
}
