import dns from 'node:dns/promises';
import net from 'node:net';

export const USER_AGENT =
  'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36';

const allowPrivateHosts = process.env.ALLOW_PRIVATE_HOSTS === '1';

export class UserError extends Error {
  constructor(message, status = 400) {
    super(message);
    this.name = 'UserError';
    this.status = status;
  }
}

function isPrivateIPv4(ip) {
  const parts = ip.split('.').map(Number);
  if (parts.length !== 4 || parts.some((n) => !Number.isInteger(n) || n < 0 || n > 255)) return true;
  const [a, b, c] = parts;
  return (
    a === 0 ||
    a === 10 ||
    a === 127 ||
    (a === 100 && b >= 64 && b <= 127) ||
    (a === 169 && b === 254) ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 192 && b === 168) ||
    (a === 192 && b === 0 && (c === 0 || c === 2)) ||
    (a === 198 && (b === 18 || b === 19)) ||
    (a === 198 && b === 51 && c === 100) ||
    (a === 203 && b === 0 && c === 113) ||
    a >= 224
  );
}

function isPrivateIPv6(ip) {
  const addr = ip.toLowerCase();
  if (addr === '::' || addr === '::1') return true;
  if (addr.startsWith('::ffff:')) return isPrivateIPv4(addr.slice(7));
  if (/^f[cd][0-9a-f]{2}:/.test(addr)) return true;
  if (/^fe[89ab][0-9a-f]:/.test(addr)) return true;
  return false;
}

function isPrivateAddress(address) {
  return net.isIPv4(address) ? isPrivateIPv4(address) : isPrivateIPv6(address);
}

export async function assertSafeUrl(raw) {
  let url;
  try {
    url = new URL(String(raw ?? '').trim());
  } catch {
    throw new UserError('链接格式不正确，请粘贴完整 URL');
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') {
    throw new UserError('仅支持 http / https 链接');
  }
  if (url.username || url.password) {
    throw new UserError('链接中包含用户名或密码，已拒绝访问');
  }
  if (!url.hostname) {
    throw new UserError('链接缺少主机名');
  }
  if (allowPrivateHosts) return url;

  const host = url.hostname.replace(/^\[|\]$/g, '');
  let addresses;
  if (net.isIP(host)) {
    addresses = [{ address: host }];
  } else {
    try {
      addresses = await dns.lookup(host, { all: true, verbatim: true });
    } catch {
      throw new UserError(`无法解析域名：${host}`);
    }
  }
  if (!addresses.length || addresses.some(({ address }) => isPrivateAddress(address))) {
    throw new UserError('出于安全考虑，不支持访问内网或本机地址');
  }
  return url;
}

export async function safeFetch(rawUrl, options = {}) {
  let current = await assertSafeUrl(rawUrl);
  let method = options.method || 'GET';
  const maxRedirects = options.maxRedirects ?? 5;

  for (let hop = 0; hop <= maxRedirects; hop += 1) {
    const response = await fetch(current, {
      method,
      headers: options.headers,
      signal: options.signal,
      redirect: 'manual',
    });

    if (response.status >= 300 && response.status < 400) {
      const location = response.headers.get('location');
      await response.body?.cancel().catch(() => {});
      if (!location) {
        throw new Error(`重定向缺少 Location（HTTP ${response.status}）`);
      }
      current = await assertSafeUrl(new URL(location, current).href);
      if (response.status === 303) method = 'GET';
      continue;
    }
    return { res: response, url: current };
  }
  throw new Error('重定向次数过多');
}

export function isAbortError(error) {
  return error?.name === 'AbortError' || error?.code === 'ABORT_ERR';
}
