// node:path/win32 — re-exports the win32 flavour of node:path.
import { win32 as impl } from 'node:path';

export default impl;
export const {
  resolve,
  normalize,
  isAbsolute,
  join,
  relative,
  toNamespacedPath,
  dirname,
  basename,
  extname,
  format,
  parse,
  matchesGlob,
  sep,
  delimiter,
  posix,
  win32,
  _makeLong,
} = impl;
