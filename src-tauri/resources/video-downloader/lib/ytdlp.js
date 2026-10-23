import path from 'node:path';
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { readdir, stat } from 'node:fs/promises';
import { UserError, isAbortError } from './safe-url.js';

const ROOT = path.resolve(import.meta.dirname, '..');

class YtDlpError extends Error {
  constructor(code, output) {
    super(output || `yt-dlp 退出码 ${code}`);
    this.name = 'YtDlpError';
    this.exitCode = code;
    this.output = output;
  }
}

function makeAbortError() {
  const error = new Error('已取消');
  error.name = 'AbortError';
  return error;
}

function killTree(child) {
  if (!child?.pid) return;
  if (process.platform === 'win32') {
    try {
      spawn('taskkill', ['/pid', String(child.pid), '/t', '/f'], { windowsHide: true, stdio: 'ignore' });
    } catch {}
  } else {
    try {
      child.kill('SIGKILL');
    } catch {}
  }
}

function lineReader(onLine) {
  let buffer = '';
  const flush = () => {
    if (buffer) {
      onLine(buffer);
      buffer = '';
    }
  };
  const push = (chunk) => {
    buffer += chunk.toString('utf8');
    const lines = buffer.split(/\r?\n/);
    buffer = lines.pop() ?? '';
    for (const line of lines) onLine(line);
    if (buffer.length > 64 * 1024) flush();
  };
  push.flush = flush;
  return push;
}

function runCapture(bin, args, { signal, timeout = 60000, maxBytes = 32 * 1024 * 1024 } = {}) {
  return new Promise((resolve, reject) => {
    let child;
    try {
      child = spawn(bin, args, { windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
    } catch (error) {
      reject(error);
      return;
    }

    let stdout = '';
    let stderr = '';
    let bytes = 0;
    let settled = false;
    let timer = null;

    const finish = (callback) => {
      if (settled) return;
      settled = true;
      if (timer) clearTimeout(timer);
      signal?.removeEventListener('abort', onAbort);
      callback();
    };

    const onAbort = () => {
      killTree(child);
      finish(() => reject(makeAbortError()));
    };

    timer = setTimeout(() => {
      killTree(child);
      finish(() => reject(new Error('yt-dlp 响应超时')));
    }, timeout);

    signal?.addEventListener('abort', onAbort, { once: true });

    child.stdout.on('data', (chunk) => {
      bytes += chunk.length;
      if (bytes > maxBytes) {
        killTree(child);
        finish(() => reject(new Error('yt-dlp 输出内容过大')));
        return;
      }
      stdout += chunk.toString('utf8');
    });
    child.stderr.on('data', (chunk) => {
      stderr = (stderr + chunk.toString('utf8')).slice(-16000);
    });
    child.on('error', (error) => {
      finish(() => reject(new YtDlpError(-1, error.message)));
    });
    child.on('close', (code) => {
      if (code === 0) {
        finish(() => resolve({ stdout, stderr }));
      } else {
        finish(() => reject(new YtDlpError(code, stderr.trim() || `yt-dlp 退出码 ${code}`)));
      }
    });
  });
}

let ytDlpDetection;
export async function detectYtDlp() {
  if (ytDlpDetection !== undefined) return ytDlpDetection;
  ytDlpDetection = null;

  const localName = process.platform === 'win32' ? 'yt-dlp.exe' : 'yt-dlp';
  const candidates = [
    path.join(ROOT, 'bin', localName),
    path.join(ROOT, 'bin', 'ytdlp-venv', process.platform === 'win32' ? 'Scripts' : 'bin', localName),
    'yt-dlp',
  ];
  for (const bin of candidates) {
    try {
      const { stdout } = await runCapture(bin, ['--version'], { timeout: 10000, maxBytes: 64 * 1024 });
      const version = stdout.trim().split(/\r?\n/).filter(Boolean).pop();
      if (version) {
        ytDlpDetection = { bin, version };
        break;
      }
    } catch {}
  }
  return ytDlpDetection;
}

let ffmpegDetection;
export async function detectFfmpeg() {
  if (ffmpegDetection !== undefined) return ffmpegDetection;
  try {
    const { stdout } = await runCapture('ffmpeg', ['-version'], { timeout: 8000, maxBytes: 64 * 1024 });
    ffmpegDetection = /ffmpeg version/i.test(stdout);
  } catch {
    ffmpegDetection = false;
  }
  return ffmpegDetection;
}

function hostOf(value) {
  try {
    return new URL(value).hostname;
  } catch {
    return null;
  }
}

function estimateSize(entry) {
  if (Number.isFinite(entry.filesize_approx) && entry.filesize_approx > 0) return entry.filesize_approx;
  if (Number.isFinite(entry.filesize) && entry.filesize > 0) return entry.filesize;
  let best = 0;
  for (const format of Array.isArray(entry.formats) ? entry.formats : []) {
    const size = Number(format.filesize || format.filesize_approx);
    if (Number.isFinite(size) && size > best) best = size;
  }
  return best || null;
}

function pickThumbnail(entry) {
  if (entry.thumbnail) return entry.thumbnail;
  const thumbnails = Array.isArray(entry.thumbnails) ? entry.thumbnails : [];
  const sorted = [...thumbnails].sort((a, b) => (b.width || 0) - (a.width || 0));
  return sorted.find((item) => item?.url)?.url || null;
}

export async function inspectWithYtDlp(bin, url, { signal } = {}) {
  let result;
  try {
    result = await runCapture(
      bin,
      ['--dump-single-json', '--skip-download', '--no-playlist', '--no-warnings', '--socket-timeout', '20', '--', url],
      { signal, timeout: 60000 },
    );
  } catch (error) {
    if (isAbortError(error)) throw error;
    throw new UserError(friendlyYtDlpError(error));
  }

  let parsed;
  try {
    const text = result.stdout.trim();
    parsed = JSON.parse(text.startsWith('{') ? text : text.slice(text.indexOf('{')));
  } catch {
    throw new UserError('yt-dlp 未返回可用的视频信息');
  }

  const entry = Array.isArray(parsed.entries) && parsed.entries.length ? parsed.entries[0] : parsed;
  if (!entry || (!entry.title && !entry.id)) {
    throw new UserError('未能从该链接解析出视频信息');
  }

  const duration = Number(entry.duration);
  const pageUrl = entry.webpage_url || url;

  return {
    kind: 'ytdlp',
    title: String(entry.title || '未命名视频').trim(),
    filename: null,
    size: estimateSize(entry),
    contentType: null,
    duration: Number.isFinite(duration) && duration > 0 ? duration : null,
    thumbnail: pickThumbnail(entry),
    extractor: entry.extractor_key || entry.extractor || null,
    host: hostOf(pageUrl),
  };
}

function parseEta(value) {
  if (!value || value === 'NA') return null;
  const parts = value.split(':').map(Number);
  if (parts.some((n) => !Number.isFinite(n))) return null;
  return parts.reduce((total, part) => total * 60 + part, 0);
}

function toNumber(value) {
  if (!value || value === 'NA') return null;
  const number = Number(value);
  return Number.isFinite(number) ? number : null;
}

async function findNewestFile(dir, since) {
  const entries = await readdir(dir, { withFileTypes: true });
  let best = null;
  for (const entry of entries) {
    if (!entry.isFile() || entry.name.endsWith('.part') || entry.name.endsWith('.ytdl')) continue;
    const full = path.join(dir, entry.name);
    const info = await stat(full).catch(() => null);
    if (!info || info.mtimeMs < since - 2000) continue;
    if (!best || info.mtimeMs > best.mtimeMs) best = { path: full, mtimeMs: info.mtimeMs };
  }
  return best?.path || null;
}

export function downloadWithYtDlp({ bin, url, dir, signal, hasFfmpeg, onProgress }) {
  return new Promise((resolve, reject) => {
    const args = [
      '--no-playlist',
      '--newline',
      '--no-warnings',
      '--no-colors',
      '--no-mtime',
      '--socket-timeout',
      '20',
      '--retries',
      '3',
      '--trim-filenames',
      '120',
      '--progress-template',
      'download:vd-progress|%(progress._percent_str)s|%(progress.downloaded_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s',
      '-o',
      path.join(dir, '%(title)s [%(id)s].%(ext)s'),
    ];

    if (hasFfmpeg) {
      args.push('-f', 'bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/b', '--merge-output-format', 'mp4');
    } else {
      args.push('-f', 'b[ext=mp4]/b');
    }
    args.push('--', url);

    let child;
    try {
      child = spawn(bin, args, { windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
    } catch (error) {
      reject(error);
      return;
    }

    const startedAt = Date.now();
    let finalPath = null;
    let destination = null;
    let lastError = '';
    let settled = false;

    const finish = (callback) => {
      if (settled) return;
      settled = true;
      signal?.removeEventListener('abort', onAbort);
      callback();
    };

    const onAbort = () => {
      killTree(child);
      finish(() => reject(makeAbortError()));
    };

    signal?.addEventListener('abort', onAbort, { once: true });

    const handleLine = (line) => {
      const text = line.trim();
      if (!text) return;

      const progress = /^vd-progress\|\s*([\d.]+|N\/A)%?\s*\|\s*(\d+|NA)\s*\|\s*(\d+|NA)\s*\|\s*([\d.]+|NA)\s*\|\s*([\d:]+|NA)\s*$/.exec(text);
      if (progress) {
        const percent = progress[1] === 'N/A' ? null : Number(progress[1]);
        onProgress?.({
          percent: Number.isFinite(percent) ? Math.min(100, percent) : null,
          received: toNumber(progress[2]),
          total: toNumber(progress[3]),
          speed: toNumber(progress[4]),
          eta: parseEta(progress[5]),
        });
        return;
      }

      const dest = /^\[download\] Destination: (.+)$/.exec(text);
      if (dest) {
        destination = dest[1].trim();
        return;
      }

      const merged =
        /^\[Merger\] Merging formats into "(.+)"$/.exec(text) ||
        /^\[download\] (.+) has already been downloaded$/.exec(text);
      if (merged) {
        finalPath = merged[1].trim();
        return;
      }

      if (text.startsWith('ERROR:')) lastError = text;
    };

    const stdoutReader = lineReader(handleLine);
    const stderrReader = lineReader(handleLine);

    child.stdout.on('data', stdoutReader);
    child.stderr.on('data', stderrReader);
    child.on('error', (error) => {
      finish(() => reject(new YtDlpError(-1, error.message)));
    });

    child.on('close', (code) => {
      stdoutReader.flush();
      stderrReader.flush();
      if (settled) return;

      if (code !== 0) {
        finish(() => reject(new YtDlpError(code, lastError || `yt-dlp 退出码 ${code}`)));
        return;
      }

      (async () => {
        let outputPath = null;
        for (const candidate of [finalPath, destination]) {
          if (candidate && existsSync(candidate)) {
            outputPath = candidate;
            break;
          }
        }
        if (!outputPath) outputPath = await findNewestFile(dir, startedAt);
        if (!outputPath) throw new Error('yt-dlp 已结束，但未找到输出的视频文件');
        const info = await stat(outputPath);
        return { path: outputPath, filename: path.basename(outputPath), size: info.size };
      })().then(
        (result) => finish(() => resolve(result)),
        (error) => finish(() => reject(error)),
      );
    });
  });
}

export function friendlyYtDlpError(error) {
  const raw = typeof error === 'string' ? error : error?.output || error?.message || '';
  const text = raw.replace(/^ERROR:\s*/gim, '').trim();

  if (/Unsupported URL/i.test(raw)) return '暂不支持该站点或链接格式';
  if (/not a valid URL/i.test(raw)) return '链接格式不正确';
  if (/Private video|This video is private/i.test(raw)) return '该视频为私享视频，无法下载';
  if (/Video unavailable|This video is unavailable|not available in your country|not available in your region|has not been made available/i.test(raw)) {
    return '视频不可用或受地区限制';
  }
  if (/Sign in|log in|login required|Authentication required|cookies|account/i.test(raw)) {
    return '该视频需要登录或 Cookies 才能访问';
  }
  if (/HTTP Error 403|403 Forbidden/i.test(raw)) return '目标站点拒绝了请求（HTTP 403）';
  if (/HTTP Error 404|404 Not Found/i.test(raw)) return '视频不存在或已被删除（HTTP 404）';
  if (/HTTP Error 429|429 Too Many Requests/i.test(raw)) return '请求过于频繁（HTTP 429），请稍后重试';
  if (/Requested format is not available/i.test(raw)) return '该视频没有可用的下载格式';
  if (/timed out|timeout/i.test(raw)) return '连接目标站点超时，请稍后重试';
  if (/Unable to download webpage|Failed to resolve|Name or service not known|getaddrinfo failed|Connection refused|Connection reset|Network is unreachable/i.test(raw)) {
    return '无法连接到目标站点，请检查网络或链接';
  }

  const lastLine = text.split(/\r?\n/).filter(Boolean).pop() || '';
  return lastLine.replace(/^ERROR:\s*/i, '').slice(0, 300) || '解析或下载失败';
}
