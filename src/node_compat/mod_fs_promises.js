// node:fs/promises — Promise-based virtual filesystem over Offscript's opt-in Host hooks.
import { promises } from 'node:fs';

export const {
  constants,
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
} = promises;

export default promises;
