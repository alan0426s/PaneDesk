import http from 'node:http';
import path from 'node:path';
import { mkdir, readFile } from 'node:fs/promises';
import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { UserError, assertSafeUrl, isAbortError } from './lib/safe-url.js';
import { probeDirect, downloadDirect } from './lib/downloader.js';
import {
  detectYtDlp,
  detectFfmpeg,
  inspectWithYtDlp,
  downloadWithYtDlp,
  friendlyYtDlpError,
} from './lib/ytdlp.js';

const ROOT = import.meta.dirname;
const PUBLIC_DIR = path.join(ROOT, 'public');
const DOWNLOAD_DIR = process.env.DOWNLOAD_DIR
  ? path.resolve(process.env.DOWNLOAD_DIR)
  : path.join(ROOT, 'downloads');
const PORT = Number(process.env.PORT) || 8787;
const HOST = '127.0.0.1';
const INSPECT_TIMEOUT = 90000;

await mkdir(DOWNLOAD_DIR, { recursive: true });
const [ytdlp, hasFfmpeg] = await Promise.all([detectYtDlp(), detectFfmpeg()]);

const SECURITY_HEADERS = {
  'x-content-type-options': 'nosniff',
  'referrer-policy': 'no-referrer',
  'content-security-policy':
    "default-src 'self'; img-src https: http: data:; style-src 'self'; script-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'",
};

const STATIC_FILES = new Map([
  ['/', ['index.html', 'text/html; charset=utf-8']],
  ['/index.html', ['index.html', 'text/html; charset=utf-8']],
  ['/app.js', ['app.js', 'text/javascript; charset=utf-8']],
  ['/style.css', ['style.css', 'text/css; charset=utf-8']],
]);

const inspectCache = new Map();
const INSPECT_CACHE_TTL = 10 * 60 * 1000;

async function resolveMedia(rawUrl, { signal } = {}) {
  const url = await assertSafeUrl(rawUrl);
  let direct = null;
  try {
    direct = await probeDirect(url.href, { signal });
  } catch (error) {
    if (isAbortError(error) || error?.name === 'TimeoutError' || error instanceof UserError) throw error;
  }
  if (direct?.kind === 'direct') return direct;
  if (!ytdlp) {
    throw new UserError('这个链接需要解析视频页面，但项目内未找到 yt-dlp，请重新安装依赖或把 yt-dlp.exe 放入 bin/');
  }
  return inspectWithYtDlp(ytdlp.bin, url.href, { signal });
}

async function inspectUrl(rawUrl, { signal } = {}) {
  const url = await assertSafeUrl(rawUrl);
  const key = url.href;
  const cached = inspectCache.get(key);
  if (cached && Date.now() - cached.at < INSPECT_CACHE_TTL) return cached.info;
  if (cached) inspectCache.delete(key);

  const info = await resolveMedia(key, { signal });
  inspectCache.set(key, { info, at: Date.now() });
  if (inspectCache.size > 50) {
    const oldest = [...inspectCache.entries()].sort((a, b) => a[1].at - b[1].at)[0];
    if (oldest) inspectCache.delete(oldest[0]);
  }
  return info;
}

function publicMedia(info) {
  return {
    kind: info.kind,
    title: info.title,
    filename: info.filename || null,
    size: info.size || null,
    contentType: info.contentType || null,
    duration: info.duration || null,
    thumbnail: info.thumbnail || null,
    extractor: info.extractor || null,
    host: info.host || null,
  };
}

const jobs = new Map();

function publicJob(job) {
  return {
    id: job.id,
    status: job.status,
    kind: job.kind || null,
    title: job.title || null,
    filename: job.filename || null,
    received: job.received || 0,
    total: job.total || null,
    percent: job.percent ?? null,
    speed: job.speed ?? null,
    eta: job.eta ?? null,
    error: job.error || null,
    outputPath: job.outputPath || null,
    startedAt: job.startedAt || null,
    finishedAt: job.finishedAt || null,
  };
}

function publish(job) {
  const payload = `data: ${JSON.stringify({ type: 'update', job: publicJob(job) })}\n\n`;
  for (const client of job.clients) {
    try {
      client.write(payload);
    } catch {}
  }
}

function makeAbortError() {
  const error = new Error('已取消');
  error.name = 'AbortError';
  return error;
}

function describeError(error) {
  if (error instanceof UserError) return error.message;
  if (error?.name === 'TimeoutError' || /timed out|timeout/i.test(error?.message || '')) {
    return '操作超时，请检查网络或稍后重试';
  }
  const message = error?.message || '';
  if (/ENOSPC|no space left/i.test(message)) return '磁盘空间不足，无法保存文件';
  if (/fetch failed|ENOTFOUND|ECONNREFUSED|ECONNRESET|EAI_AGAIN|ETIMEDOUT|socket hang up/i.test(message)) {
    return '连接目标服务器失败，请检查网络或稍后重试';
  }
  return friendlyYtDlpError(error);
}

async function runJob(job) {
  const signal = job.controller.signal;
  try {
    job.status = 'resolving';
    publish(job);

    const info = await inspectUrl(job.url, { signal });
    if (signal.aborted) throw makeAbortError();

    job.kind = info.kind;
    job.title = info.title;
    job.filename = info.filename || null;
    job.total = info.size || null;
    job.status = 'downloading';
    job.startedAt = Date.now();
    publish(job);

    const onProgress = (progress) => {
      if (signal.aborted) return;
      if (progress.received != null) job.received = progress.received;
      if (progress.total) job.total = progress.total;
      if (progress.percent != null) job.percent = progress.percent;
      else if (job.total) job.percent = Math.min(100, (job.received / job.total) * 100);
      job.speed = progress.speed ?? null;
      job.eta = progress.eta ?? null;
      publish(job);
    };

    let result;
    if (info.kind === 'direct') {
      result = await downloadDirect({ url: job.url, dir: DOWNLOAD_DIR, signal, onProgress });
    } else {
      result = await downloadWithYtDlp({
        bin: ytdlp.bin,
        url: job.url,
        dir: DOWNLOAD_DIR,
        signal,
        hasFfmpeg,
        onProgress,
      });
    }
    if (signal.aborted) throw makeAbortError();

    job.status = 'done';
    job.filename = result.filename;
    job.outputPath = result.path;
    job.received = result.size ?? job.received;
    job.total = job.total || result.size || null;
    job.percent = 100;
    job.speed = null;
    job.eta = 0;
    job.finishedAt = Date.now();
    publish(job);
  } catch (error) {
    const aborted = signal.aborted || isAbortError(error);
    job.finishedAt = job.finishedAt || Date.now();
    if (aborted) {
      job.status = 'canceled';
      job.error = null;
      job.speed = null;
      job.eta = null;
    } else {
      job.status = 'error';
      job.error = describeError(error);
      job.speed = null;
      job.eta = null;
      console.error(`[job ${job.id}]`, error);
    }
    publish(job);
  } finally {
    job.controller = null;
  }
}

function startJob(rawUrl) {
  const job = {
    id: randomUUID(),
    url: rawUrl,
    status: 'queued',
    kind: null,
    title: null,
    filename: null,
    received: 0,
    total: null,
    percent: null,
    speed: null,
    eta: null,
    error: null,
    outputPath: null,
    createdAt: Date.now(),
    startedAt: null,
    finishedAt: null,
    clients: new Set(),
    controller: new AbortController(),
  };
  jobs.set(job.id, job);
  runJob(job).catch((error) => console.error('[job crash]', error));
  return job;
}

function cancelJob(job) {
  if (!job.controller) return false;
  if (['done', 'error', 'canceled'].includes(job.status)) return false;
  job.status = 'canceled';
  job.speed = null;
  job.eta = null;
  job.finishedAt = Date.now();
  publish(job);
  job.controller.abort();
  return true;
}

function sendJson(res, status, data) {
  if (res.headersSent) return;
  const body = JSON.stringify(data);
  res.writeHead(status, {
    ...SECURITY_HEADERS,
    'content-type': 'application/json; charset=utf-8',
    'cache-control': 'no-store',
  });
  res.end(body);
}

function readJson(req) {
  const type = String(req.headers['content-type'] || '').toLowerCase();
  if (!type.includes('application/json')) {
    throw new UserError('请求 Content-Type 必须为 application/json', 415);
  }
  return new Promise((resolve, reject) => {
    let size = 0;
    const chunks = [];
    req.on('data', (chunk) => {
      size += chunk.length;
      if (size > 16 * 1024) {
        reject(new UserError('请求内容过大', 413));
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });
    req.on('end', () => {
      try {
        const text = Buffer.concat(chunks).toString('utf8');
        resolve(text ? JSON.parse(text) : {});
      } catch {
        reject(new UserError('请求数据不是合法的 JSON'));
      }
    });
    req.on('error', (error) => reject(error));
  });
}

function sameOrigin(req) {
  const origin = req.headers.origin;
  if (!origin) return true;
  try {
    return new URL(origin).host === req.headers.host;
  } catch {
    return false;
  }
}

function attachEvents(req, res, job) {
  res.writeHead(200, {
    ...SECURITY_HEADERS,
    'content-type': 'text/event-stream; charset=utf-8',
    'cache-control': 'no-cache, no-transform',
    connection: 'keep-alive',
    'x-accel-buffering': 'no',
  });
  res.write(': connected\n\n');
  res.write(`data: ${JSON.stringify({ type: 'update', job: publicJob(job) })}\n\n`);
  job.clients.add(res);

  const heartbeat = setInterval(() => {
    try {
      res.write(': ping\n\n');
    } catch {}
  }, 15000);

  const cleanup = () => {
    clearInterval(heartbeat);
    job.clients.delete(res);
  };
  req.on('close', cleanup);
  res.on('close', cleanup);
}

async function handleRequest(req, res) {
  const url = new URL(req.url, 'http://localhost');
  const pathname = url.pathname;

  if (pathname === '/favicon.ico') {
    res.writeHead(204);
    res.end();
    return;
  }

  if (req.method === 'GET' && STATIC_FILES.has(pathname)) {
    const [file, type] = STATIC_FILES.get(pathname);
    try {
      const content = await readFile(path.join(PUBLIC_DIR, file));
      res.writeHead(200, { ...SECURITY_HEADERS, 'content-type': type, 'cache-control': 'no-store' });
      res.end(content);
    } catch {
      res.writeHead(404, { ...SECURITY_HEADERS, 'content-type': 'text/plain; charset=utf-8' });
      res.end('Not found');
    }
    return;
  }

  if (!pathname.startsWith('/api/')) {
    sendJson(res, 404, { error: '未找到该路径' });
    return;
  }

  if (req.method !== 'GET' && !sameOrigin(req)) {
    sendJson(res, 403, { error: '禁止跨站请求' });
    return;
  }

  if (pathname === '/api/health' && req.method === 'GET') {
    sendJson(res, 200, {
      ok: true,
      ytdlp: ytdlp ? { version: ytdlp.version } : null,
      ffmpeg: hasFfmpeg,
      downloadDir: DOWNLOAD_DIR,
      canOpenFolder: process.platform === 'win32',
    });
    return;
  }

  if (pathname === '/api/inspect' && req.method === 'POST') {
    const body = await readJson(req);
    const rawUrl = String(body?.url || '').trim();
    if (!rawUrl) throw new UserError('请先粘贴视频链接');

    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), INSPECT_TIMEOUT);
    let info;
    try {
      info = await inspectUrl(rawUrl, { signal: controller.signal });
    } catch (error) {
      if (controller.signal.aborted) throw new UserError('解析超时，请检查网络或稍后重试');
      throw error;
    } finally {
      clearTimeout(timer);
    }
    sendJson(res, 200, { media: publicMedia(info) });
    return;
  }

  if (pathname === '/api/download' && req.method === 'POST') {
    const body = await readJson(req);
    const rawUrl = String(body?.url || '').trim();
    if (!rawUrl) throw new UserError('请先粘贴视频链接');
    await assertSafeUrl(rawUrl);
    const job = startJob(rawUrl);
    sendJson(res, 202, { job: publicJob(job) });
    return;
  }

  const eventsMatch = /^\/api\/jobs\/([0-9a-f-]+)\/events$/.exec(pathname);
  if (eventsMatch && req.method === 'GET') {
    const job = jobs.get(eventsMatch[1]);
    if (!job) throw new UserError('下载任务不存在', 404);
    attachEvents(req, res, job);
    return;
  }

  const cancelMatch = /^\/api\/jobs\/([0-9a-f-]+)\/cancel$/.exec(pathname);
  if (cancelMatch && req.method === 'POST') {
    const job = jobs.get(cancelMatch[1]);
    if (!job) throw new UserError('下载任务不存在', 404);
    const canceled = cancelJob(job);
    if (!canceled) throw new UserError('任务已结束，无法取消', 409);
    sendJson(res, 200, { job: publicJob(job) });
    return;
  }

  if (pathname === '/api/open-downloads' && req.method === 'POST') {
    if (process.platform !== 'win32') throw new UserError('当前系统不支持打开下载文件夹');
    try {
      spawn('explorer.exe', [DOWNLOAD_DIR], { detached: true, stdio: 'ignore' }).unref();
    } catch {
      throw new UserError('无法打开下载文件夹');
    }
    sendJson(res, 200, { ok: true });
    return;
  }

  sendJson(res, 404, { error: '接口不存在' });
}

const server = http.createServer((req, res) => {
  handleRequest(req, res).catch((error) => {
    const status = error instanceof UserError ? error.status : 500;
    if (status >= 500) console.error(error);
    if (!res.headersSent) sendJson(res, status, { error: describeError(error) });
    else res.end();
  });
});

server.on('error', (error) => {
  if (error.code === 'EADDRINUSE') {
    console.error(`端口 ${PORT} 已被占用，请设置 PORT 环境变量后重试`);
  } else {
    console.error(error);
  }
  process.exit(1);
});

server.listen(PORT, HOST, () => {
  console.log('');
  console.log(`  视频下载器已启动   http://${HOST}:${PORT}`);
  console.log(`  保存目录           ${DOWNLOAD_DIR}`);
  console.log(`  yt-dlp             ${ytdlp ? ytdlp.version : '未安装'}`);
  console.log(`  ffmpeg             ${hasFfmpeg ? '已就绪' : '未安装'}`);
  console.log('');
});
