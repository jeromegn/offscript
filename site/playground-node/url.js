import { resolve } from './path.js';

export const URL = globalThis.URL;
export const URLSearchParams = globalThis.URLSearchParams;

export function fileURLToPath(input) {
  const url = typeof input === 'string' ? new URL(input) : input;
  if (!(url instanceof URL) || url.protocol !== 'file:' || url.host) {
    throw new TypeError('Expected a local file: URL');
  }
  if (url.pathname.toLowerCase().includes('%2f')) throw new TypeError('Encoded / in file URL');
  return decodeURIComponent(url.pathname);
}

export function pathToFileURL(path) {
  const full = resolve(path);
  return new URL('file://' + full.split('/').map(encodeURIComponent).join('/') +
    (full !== '/' && path.endsWith('/') ? '/' : ''));
}

export default { URL, URLSearchParams, fileURLToPath, pathToFileURL };
