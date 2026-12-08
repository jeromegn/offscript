// node:fs/promises — Promise-based virtual filesystem over Offscript's opt-in Host hooks.
import { promises } from 'node:fs';

export const {
  constants,
  open,
  readFile,
  writeFile,
  appendFile,
  mkdir,
  readdir,
  stat,
  lstat,
  access,
  unlink,
  rm,
  rmdir,
  rename,
  copyFile,
  realpath,
  mkdtemp,
  truncate,
  cp,
} = promises;

export default promises;
