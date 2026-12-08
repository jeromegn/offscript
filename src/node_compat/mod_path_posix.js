// node:path/posix — re-exports the posix flavour of node:path.
import { posix as impl } from 'node:path';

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
