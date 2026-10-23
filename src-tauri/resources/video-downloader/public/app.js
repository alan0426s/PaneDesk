const $ = (id) => document.getElementById(id);
const jobTemplate = $('job-template');
const state = {
  media: null,
  mediaUrl: null,
  jobs: new Map(),
  sources: new Map(),
};

async function api(path, { method = 'GET', body } = {}) {
  const response = await fetch(path, {
    method,
    headers: body !== undefined ? { 'content-type': 'application/json' } : undefined,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    throw new Error(data?.error || `请求失败（HTTP ${response.status}）`);
  }
  return data;
}

function updatePill(pill, textNode, text, ok) {
  pill.classList.toggle('is-ok', ok);
  pill.classList.toggle('is-off', !ok);
  textNode.textContent = text;
}

async function loadHealth() {
  try {
    const health = await api('/api/health');
    updatePill($('ytdlp-pill'), $('ytdlp-text'), health.ytdlp ? `yt-dlp ${health.ytdlp.version}` : 'yt-dlp 未安装', Boolean(health.ytdlp));
    updatePill($('ffmpeg-pill'), $('ffmpeg-text'), health.ffmpeg ? 'ffmpeg 已就绪' : 'ffmpeg 未安装', Boolean(health.ffmpeg));
    if (health.downloadDir) $('download-dir').textContent = health.downloadDir;
    $('open-folder-btn').hidden = !health.canOpenFolder;
    if (!health.ytdlp) {
      $('hint').textContent = '支持 MP4 / WebM 等媒体直链；站点解析不可用：未检测到 yt-dlp。';
    }
  } catch {
    updatePill($('ytdlp-pill'), $('ytdlp-text'), '服务未连接', false);
    $('ffmpeg-pill').hidden = true;
    showFormError('本地服务连接失败，请确认 npm start 仍在运行');
  }
}

function normalizeUrl(value) {
  const cleaned = value.trim().replace(/^["'<]+|["'>]+$/g, '').trim();
  if (!cleaned) return cleaned;
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(cleaned)) return cleaned;
  if (cleaned.startsWith('//')) return `https:${cleaned}`;
  return `https://${cleaned.replace(/^\/+/, '')}`;
}

function setInspecting(busy) {
  const button = $('inspect-btn');
  button.disabled = busy;
  button.classList.toggle('is-loading', busy);
  button.querySelector('.btn-label').textContent = busy ? '解析中' : '解析';
}

function showFormError(message) {
  const element = $('form-error');
  element.textContent = message;
  element.hidden = false;
}

function hideFormError() {
  $('form-error').hidden = true;
}

function formatBytes(bytes) {
  const value = Number(bytes);
  if (!Number.isFinite(value) || value <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let index = 0;
  let size = value;
  while (size >= 1024 && index < units.length - 1) {
    size /= 1024;
    index += 1;
  }
  return `${size >= 100 || index === 0 ? Math.round(size) : size.toFixed(1)} ${units[index]}`;
}

function formatDuration(seconds) {
  const value = Number(seconds);
  if (!Number.isFinite(value) || value < 0) return '';
  const total = Math.round(value);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  if (hours > 0) {
    return `${hours}:${String(minutes).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
  }
  return `${minutes}:${String(secs).padStart(2, '0')}`;
}

function renderMedia(media) {
  $('media-title').textContent = media.title || '未命名视频';

  const badge = $('media-badge');
  badge.textContent = media.kind === 'ytdlp' ? '站点解析' : '直链文件';
  badge.dataset.kind = media.kind || 'direct';

  const meta = [];
  if (media.size) meta.push(formatBytes(media.size));
  if (media.duration) meta.push(formatDuration(media.duration));
  if (media.extractor) meta.push(media.extractor);
  $('media-meta').textContent = meta.length ? meta.join('  ·  ') : '大小未知';
  $('media-host').textContent = [media.host, media.filename].filter(Boolean).join('  ·  ');

  const duration = $('media-duration');
  if (media.duration) {
    duration.hidden = false;
    duration.textContent = formatDuration(media.duration);
  } else {
    duration.hidden = true;
    duration.textContent = '';
  }

  const thumb = $('media-thumb');
  const fallback = $('media-thumb-fallback');
  thumb.hidden = true;
  thumb.removeAttribute('src');
  fallback.hidden = false;
  if (media.thumbnail) {
    thumb.alt = media.title || '';
    thumb.onload = () => {
      thumb.hidden = false;
      fallback.hidden = true;
    };
    thumb.onerror = () => {
      thumb.hidden = true;
      thumb.removeAttribute('src');
      fallback.hidden = false;
    };
    thumb.src = media.thumbnail;
  }

  $('media-card').hidden = false;
}

async function inspectLink(event) {
  event.preventDefault();
  const input = $('url-input');
  const raw = input.value.trim();
  if (!raw) {
    input.focus();
    return;
  }

  const normalized = normalizeUrl(raw);
  input.value = normalized;
  hideFormError();
  setInspecting(true);
  $('media-card').hidden = true;

  try {
    const data = await api('/api/inspect', { method: 'POST', body: { url: normalized } });
    if (!data?.media) throw new Error('未能获取视频信息');
    state.media = data.media;
    state.mediaUrl = normalized;
    renderMedia(data.media);
  } catch (error) {
    state.media = null;
    state.mediaUrl = null;
    showFormError(error.message);
  } finally {
    setInspecting(false);
  }
}

async function startDownload() {
  if (!state.mediaUrl) return;
  const button = $('download-btn');
  button.disabled = true;
  try {
    const data = await api('/api/download', { method: 'POST', body: { url: state.mediaUrl } });
    if (data?.job) {
      upsertJob(data.job);
      subscribeToJob(data.job.id);
      hideFormError();
    }
  } catch (error) {
    showFormError(error.message);
  } finally {
    button.disabled = false;
  }
}

function isTerminal(status) {
  return status === 'done' || status === 'error' || status === 'canceled';
}

function subscribeToJob(id) {
  if (state.sources.has(id)) return;
  const source = new EventSource(`/api/jobs/${encodeURIComponent(id)}/events`);
  state.sources.set(id, source);

  source.onmessage = (event) => {
    let payload;
    try {
      payload = JSON.parse(event.data);
    } catch {
      return;
    }
    if (payload?.type !== 'update' || !payload.job) return;
    upsertJob(payload.job);
    if (isTerminal(payload.job.status)) {
      source.close();
      state.sources.delete(id);
    }
  };

  source.onerror = () => {
    const job = state.jobs.get(id);
    if (job && isTerminal(job.status)) {
      source.close();
      state.sources.delete(id);
    }
  };
}

function upsertJob(job) {
  state.jobs.set(job.id, job);
  let element = document.querySelector(`.job[data-job-id="${CSS.escape(job.id)}"]`);
  if (!element) {
    element = jobTemplate.content.firstElementChild.cloneNode(true);
    element.dataset.jobId = job.id;
    $('job-list').prepend(element);
  }
  renderJob(element, job);
  $('empty-state').hidden = $('job-list').children.length > 0;
}

function renderJob(element, job) {
  const status = job.status || 'queued';
  element.dataset.state = status;

  const title = job.filename || job.title || '解析视频中…';
  const titleElement = element.querySelector('.job-title');
  titleElement.textContent = title;
  titleElement.title = title;

  const percent = Number.isFinite(job.percent) ? Math.min(100, Math.max(0, job.percent)) : null;
  const progress = element.querySelector('.progress');
  const fill = element.querySelector('.progress-fill');
  const statusElement = element.querySelector('.job-status');

  progress.classList.remove('is-indeterminate');
  progress.removeAttribute('aria-valuenow');

  if (status === 'queued' || status === 'resolving') {
    progress.classList.add('is-indeterminate');
    fill.style.width = '';
    progress.setAttribute('aria-valuetext', status === 'queued' ? '准备中' : '解析中');
    statusElement.textContent = status === 'queued' ? '准备中' : '解析中';
  } else if (status === 'downloading') {
    if (percent == null) {
      progress.classList.add('is-indeterminate');
      fill.style.width = '';
      progress.setAttribute('aria-valuetext', '下载中');
      statusElement.textContent = '下载中';
    } else {
      fill.style.width = `${percent}%`;
      progress.setAttribute('aria-valuenow', String(Math.round(percent)));
      progress.setAttribute('aria-valuetext', `${percent.toFixed(1)}%`);
      statusElement.textContent = `${percent.toFixed(1)}%`;
    }
  } else if (status === 'done') {
    fill.style.width = '100%';
    progress.setAttribute('aria-valuenow', '100');
    progress.setAttribute('aria-valuetext', '完成');
    statusElement.textContent = '完成';
  } else if (status === 'error') {
    fill.style.width = percent != null ? `${percent}%` : '0%';
    progress.setAttribute('aria-valuetext', '失败');
    statusElement.textContent = '失败';
  } else {
    fill.style.width = percent != null ? `${percent}%` : '0%';
    progress.setAttribute('aria-valuetext', '已取消');
    statusElement.textContent = '已取消';
  }

  const meta = [];
  if (status === 'queued') {
    meta.push('等待开始…');
  } else if (status === 'resolving') {
    meta.push('正在解析视频信息…');
  } else if (status === 'downloading') {
    meta.push(job.total ? `${formatBytes(job.received)} / ${formatBytes(job.total)}` : formatBytes(job.received));
    if (job.speed) meta.push(`${formatBytes(job.speed)}/s`);
    if (job.eta != null && job.eta > 0) meta.push(`剩余 ${formatDuration(job.eta)}`);
  } else if (status === 'done') {
    meta.push(job.received ? `${formatBytes(job.received)} · 已保存` : '已保存到本地');
  } else if (status === 'error') {
    meta.push('下载未完成');
  } else {
    meta.push('任务已取消');
  }
  element.querySelector('.job-meta').textContent = meta.join('  ·  ');

  const active = status === 'queued' || status === 'resolving' || status === 'downloading';
  const cancelButton = element.querySelector('.job-cancel');
  cancelButton.hidden = !active;
  if (!active) cancelButton.disabled = false;

  const copyButton = element.querySelector('.job-copy');
  copyButton.hidden = !(status === 'done' && job.outputPath);
  if (!copyButton.hidden) copyButton.textContent = '复制路径';

  const pathElement = element.querySelector('.job-path');
  if (status === 'done' && job.outputPath) {
    pathElement.hidden = false;
    pathElement.textContent = job.outputPath;
  } else {
    pathElement.hidden = true;
    pathElement.textContent = '';
  }

  const errorElement = element.querySelector('.job-error');
  if (status === 'error' && job.error) {
    errorElement.hidden = false;
    errorElement.textContent = job.error;
  } else {
    errorElement.hidden = true;
    errorElement.textContent = '';
  }
}

async function copyText(text) {
  if (navigator.clipboard?.writeText) {
    await navigator.clipboard.writeText(text);
    return;
  }
  const area = document.createElement('textarea');
  area.value = text;
  area.setAttribute('readonly', '');
  area.style.position = 'fixed';
  area.style.opacity = '0';
  document.body.appendChild(area);
  area.select();
  const copied = document.execCommand('copy');
  area.remove();
  if (!copied) throw new Error('复制失败');
}

async function handleJobClick(event) {
  const card = event.target.closest('.job');
  if (!card) return;

  const jobId = card.dataset.jobId;
  const job = state.jobs.get(jobId);

  const cancelButton = event.target.closest('.job-cancel');
  if (cancelButton) {
    cancelButton.disabled = true;
    try {
      await api(`/api/jobs/${jobId}/cancel`, { method: 'POST', body: {} });
    } catch (error) {
      cancelButton.disabled = false;
      showFormError(error.message);
    }
    return;
  }

  const copyButton = event.target.closest('.job-copy');
  if (copyButton && job?.outputPath) {
    try {
      await copyText(job.outputPath);
      copyButton.textContent = '已复制';
    } catch {
      copyButton.textContent = '复制失败';
    }
    setTimeout(() => {
      copyButton.textContent = '复制路径';
    }, 1600);
  }
}

async function openDownloads() {
  const button = $('open-folder-btn');
  button.disabled = true;
  try {
    await api('/api/open-downloads', { method: 'POST', body: {} });
  } catch (error) {
    showFormError(error.message);
  } finally {
    button.disabled = false;
  }
}

$('inspect-form').addEventListener('submit', inspectLink);
$('download-btn').addEventListener('click', startDownload);
$('open-folder-btn').addEventListener('click', openDownloads);
$('job-list').addEventListener('click', handleJobClick);

loadHealth();
