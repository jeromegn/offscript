// node:child_process — sandboxed deny-by-default child_process surface.
// Allows static imports from SDKs (e.g. @anthropic-ai/sdk) while refusing
// subprocess execution cleanly with EACCES.
// Zero RegExp literals (runtime source rule).
import { EventEmitter } from 'node:events';

function denyError(fnName) {
  const err = new Error(
    `EACCES: child_process.${fnName}() is not permitted in this sandboxed runtime`,
  );
  err.code = 'EACCES';
  err.errno = -13;
  err.syscall = fnName;
  return err;
}

export class ChildProcess extends EventEmitter {
  constructor() {
    super();
    throw denyError('ChildProcess');
  }
}

export function spawn(_command, _args, _options) {
  throw denyError('spawn');
}

export function spawnSync(_command, _args, _options) {
  throw denyError('spawnSync');
}

export function exec(_command, _options, _callback) {
  throw denyError('exec');
}

export function execSync(_command, _options) {
  throw denyError('execSync');
}

export function execFile(_file, _args, _options, _callback) {
  throw denyError('execFile');
}

export function execFileSync(_file, _args, _options) {
  throw denyError('execFileSync');
}

export function fork(_modulePath, _args, _options) {
  throw denyError('fork');
}

const childProcessExports = {
  ChildProcess,
  spawn,
  spawnSync,
  exec,
  execSync,
  execFile,
  execFileSync,
  fork,
};

export default childProcessExports;
