import { createWriteStream, existsSync } from 'node:fs';
import { rename, unlink } from 'node:fs/promises';
import path from 'node:path';
import { randomBytes } from 'node:crypto';
import { Readable, Transform } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { safeFetch, UserError, USER_AGENT, isAbortError } from './safe-url.js';

const MEDIA_PATH_RE = /\.(mp4|m4v|webm|mkv|mov|avi|flv|wmv|ts|mp3|m4a|aac|wav|ogg|opus)$/i;
const PLAYLIST_RE = /\.(m3u8|mpd)$/i;

const EXT_BY_TYPE = {
  'video/mp4': 'mp4',
  'video/webm': 'webm',
  'video/quicktime': 'mov',
  'video/x-matroska': 'mkv',
  'video/x-msvideo': 'avi',
  'video/x-flv': 'flv',
  'video/mp2t': 'ts',
  'audio/mpeg': 'mp3',
  'audio/mp4': 'm4a',
  'audio/aac': 'aac',
  'audio/wav': 'wav',
  'audio/ogg': 'ogg',
  'audio/opus': 'opus',
  'application/mp4': 'mp4',
};

function requestHeaders() {
  return {
    'user-agent': USER_AGENT,
    accept: '*/*',
    'accept-encoding': 'identity',
    'accept-language': 'zh-CN,zh;q=0.9,en;q=0.8',
  };
}

function normalizeType(value) {
  return (value || '').split(';')[0].trim().toLowerCase();
}

function isDirectMedia(contentType, url) {
  const type = normalizeType(contentType);
  if (PLAYLIST_RE.test(url.pathname)) return false;
  if (type.includes('mpegurl') || type.includes('dash+xml')) return false;
  if (type.startsWith('video/') || type.startsWith('audio/')) return true;
  if (type === 'application/octet-stream' || type === 'binary/octet-stream' || type === 'application/mp4') {
    return MEDIA_PATH_RE.test(url.pathname);
  }
  if (!type) return MEDIA_PATH_RE.test(url.pathname);
  return false;
}

function parseContentDisposition(value) {
  if (!value) return null;
  const encoded = /filename\*\s*=\s*([^;]+)/i.exec(value);
  if (encoded) {
    let raw = encoded[1].trim().replace(/^"|"$/g, '');
    const sep = raw.indexOf("''");
    if (sep !== -1) {
      raw = raw.slice(sep + 2);
    } else {
      const first = raw.indexOf("'");
      const second = raw.indexOf("'", first + 1);
      if (first !== -1 && second !== -1) raw = raw.slice(second + 1);
    }
    try {
      return decodeURIComponent(raw);
    } catch {
      return raw;
    }
  }
  const quoted = /filename\s*=\s*"([^"]*)"/i.exec(value);
  if (quoted) return quoted[1];
  const plain = /filename\s*=\s*([^;]+)/i.exec(value);
  return plain ? plain[1].trim() : null;
}

function sanitizeFilename(name) {
  let result = String(name || '')
    .replace(/[\u0000-\u001f\u007f]/g, '')
    .replace(/[\\/:*?"<>|]/g, '_')
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/^[. ]+|[. ]+$/g, '');
  if (!result) result = 'video';
  if (/^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\..*)?$/i.test(result)) result = `_${result}`;
  if (result.length > 150) {
    const ext = (result.match(/\.[a-z0-9]{1,5}$/i) || [''])[0];
    result = result.slice(0, 150 - ext.length) + ext;
  }
  return result;
}

function pickFilename(disposition, url, contentType) {
  let name = parseContentDisposition(disposition);
  if (!name) {
    const segment = url.pathname.split('/').filter(Boolean).pop() || '';
    try {
      name = decodeURIComponent(segment);
    } catch {
      name = segment;
    }
  }
  name = sanitizeFilename(name || 'video');

  const ext = path.extname(name);
  if (!MEDIA_PATH_RE.test(ext)) {
    const guessed = EXT_BY_TYPE[normalizeType(contentType)];
    if (guessed) {
      if (ext && /^\.[a-z0-9]{1,5}$/i.test(ext)) name = name.slice(0, -ext.length);
      name = sanitizeFilename(`${name}.${guessed}`);
    }
  }
  return name;
}

function stripExtension(name) {
  return MEDIA_PATH_RE.test(name) ? name.replace(/\.[^.]+$/, '') : name;
}

function buildDirectInfo(res, finalUrl, partial) {
  const contentType = normalizeType(res.headers.get('content-type')) || null;
  let size = null;
  if (partial || res.status === 206) {
    const range = res.headers.get('content-range') || '';
    const match = /\/(\d+)\s*$/.exec(range);
    if (match) size = Number(match[1]);
  }
  if (!size) {
    const length = Number(res.headers.get('content-length'));
    if (Number.isFinite(length) && length > 0) size = length;
  }
  const filename = pickFilename(res.headers.get('content-disposition'), finalUrl, contentType);
  return {
    kind: 'direct',
    title: stripExtension(filename),
    filename,
    size,
    contentType,
    duration: null,
    thumbnail: null,
    extractor: null,
    host: finalUrl.hostname,
  };
}

async function tryFetch(url, options, signal) {
  try {
    return await safeFetch(url, { ...options, signal });
  } catch (error) {
    if (isAbortError(error) || error?.name === 'TimeoutError' || error instanceof UserError) throw error;
    return null;
  }
}

export async function probeDirect(url, { signal } = {}) {
  const timeoutSignal = AbortSignal.timeout(30000);
  const probeSignal = signal ? AbortSignal.any([signal, timeoutSignal]) : timeoutSignal;

  const head = await tryFetch(url, { method: 'HEAD', headers: requestHeaders() }, probeSignal);
  let headInfo = null;
  if (head) {
    if (head.res.ok && isDirectMedia(head.res.headers.get('content-type') || '', head.url)) {
      headInfo = buildDirectInfo(head.res, head.url, false);
    }
    await head.res.body?.cancel().catch(() => {});
    if (headInfo?.size) return headInfo;
  }

  const ranged = await tryFetch(url, { headers: { ...requestHeaders(), Range: 'bytes=0-1' } }, probeSignal);
  if (!ranged) return headInfo || { kind: 'page' };

  let info = headInfo;
  const usable = ranged.res.status === 200 || ranged.res.status === 206;
  if (usable && isDirectMedia(ranged.res.headers.get('content-type'), ranged.url)) {
    const rangedInfo = buildDirectInfo(ranged.res, ranged.url, ranged.res.status === 206);
    info = {
      ...(headInfo || {}),
      ...rangedInfo,
      size: rangedInfo.size || headInfo?.size || null,
      filename: rangedInfo.filename || headInfo?.filename,
      title: rangedInfo.title || headInfo?.title,
    };
  }
  await ranged.res.body?.cancel().catch(() => {});
  return info || { kind: 'page' };
}

function uniquePath(dir, filename) {
  const ext = path.extname(filename);
  const base = ext ? filename.slice(0, -ext.length) : filename;
  let candidate = path.join(dir, filename);
  let index = 2;
  while (existsSync(candidate)) {
    candidate = path.join(dir, `${base} (${index})${ext}`);
    index += 1;
  }
  return candidate;
}

export async function downloadDirect({ url, dir, signal, onProgress }) {
  const { res, url: finalUrl } = await safeFetch(url, { headers: requestHeaders(), signal });

  if (!res.ok) {
    await res.body?.cancel().catch(() => {});
    throw new UserError(`下载失败：服务器返回 HTTP ${res.status}`);
  }

  const contentType = normalizeType(res.headers.get('content-type'));
  if (contentType.startsWith('text/html')) {
    await res.body?.cancel().catch(() => {});
    throw new UserError('该链接返回的是网页而不是视频文件，无法直接下载');
  }
  if (!res.body) {
    throw new UserError('服务器未返回视频内容');
  }

  const filename = pickFilename(res.headers.get('content-disposition'), finalUrl, contentType);
  const target = uniquePath(dir, filename);
  const part = `${target}.${randomBytes(4).toString('hex')}.part`;
  const totalLength = Number(res.headers.get('content-length'));
  const total = Number.isFinite(totalLength) && totalLength > 0 ? totalLength : null;

  let received = 0;
  let lastTime = Date.now();
  let lastBytes = 0;
  let speed = 0;
  let eta = null;
  const startedAt = Date.now();

  const meter = new Transform({
    transform(chunk, _encoding, callback) {
      received += chunk.length;
      const now = Date.now();
      const elapsed = now - lastTime;
      if (elapsed >= 250) {
        speed = Math.round(((received - lastBytes) * 1000) / elapsed);
        eta = total ? Math.max(0, Math.round((total - received) / Math.max(speed, 1))) : null;
        lastTime = now;
        lastBytes = received;
        onProgress?.({
          received,
          total,
          percent: total ? Math.min(100, (received / total) * 100) : null,
          speed,
          eta,
        });
      }
      callback(null, chunk);
    },
  });

  onProgress?.({ received: 0, total, percent: 0, speed: 0, eta: null });

  const output = createWriteStream(part, { flags: 'wx' });
  try {
    await pipeline(Readable.fromWeb(res.body), meter, output, { signal });
    const elapsed = Math.max(1, (Date.now() - startedAt) / 1000);
    speed = Math.round(received / elapsed);
    onProgress?.({
      received,
      total,
      percent: total ? Math.min(100, (received / total) * 100) : 100,
      speed,
      eta: 0,
    });
    await rename(part, target);
    return { path: target, filename: path.basename(target), size: received };
  } catch (error) {
    await unlink(part).catch(() => {});
    if (signal?.aborted || isAbortError(error)) {
      const aborted = new Error('下载已取消');
      aborted.name = 'AbortError';
      throw aborted;
    }
    throw error;
  }
}
