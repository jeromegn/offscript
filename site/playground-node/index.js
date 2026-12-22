import { Buffer } from './buffer.js';
import process from './process.js';

// The file tree is materialized by node:fs on first use. Keep the original
// text shared until a write and return only the files touched by the script.
export let files;
export const writes = new Map();

export function setup(config) {
  files = config.files || {};
  process.argv.push(process.execPath, '/work/' + config.entry, ...(config.argv || []));
  Object.assign(process.env, config.env);
  globalThis.global = globalThis;
  globalThis.process = process;
  globalThis.Buffer = Buffer;
}

export function changes() {
  const result = Object.create(null);
  for (const [key, bytes] of writes) result[key] = bytes === null ? null : bytes.toString('utf8');
  return result;
}
