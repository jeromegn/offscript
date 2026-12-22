import { promises } from '../fs.js';
export const {
  readFile, writeFile, appendFile, mkdir, readdir, stat, lstat, access,
  unlink, rm, rmdir, rename, copyFile, realpath, constants,
} = promises;
export default promises;
