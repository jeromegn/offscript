// node:process
const p = __es.node_core.process;
export default p;
// Named imports are called without a receiver, so methods that use `this` are bound to `process`.
const bind = (name) => {
  const fn = p[name];
  return typeof fn === 'function' ? fn.bind(p) : fn;
};
export const {
  env, version, versions, release, platform, arch, argv, argv0, execArgv, execPath, pid, ppid, title, stdout,
  stderr, stdin, config, features, allowedNodeEnvironmentFlags, nextTick, cwd, chdir, hrtime, emitWarning, uptime,
  memoryUsage, exit, exitCode, kill, umask, cpuUsage, resourceUsage, abort, reallyExit, binding, dlopen,
  getBuiltinModule, setUncaughtExceptionCaptureCallback, hasUncaughtExceptionCaptureCallback,
  setSourceMapsEnabled, getActiveResourcesInfo, constrainedMemory, availableMemory,
  getuid, geteuid, getgid, getegid, getgroups, openStdin, ref, unref, threadCpuUsage, loadEnvFile,
  noDeprecation, debugPort, sourceMapsEnabled, moduleLoadList, domain,
} = p;
export const on = bind('on');
export const once = bind('once');
export const off = bind('off');
export const emit = bind('emit');
export const addListener = bind('addListener');
export const prependListener = bind('prependListener');
export const prependOnceListener = bind('prependOnceListener');
export const removeListener = bind('removeListener');
export const removeAllListeners = bind('removeAllListeners');
export const listeners = bind('listeners');
export const rawListeners = bind('rawListeners');
export const listenerCount = bind('listenerCount');
export const eventNames = bind('eventNames');
export const setMaxListeners = bind('setMaxListeners');
export const getMaxListeners = bind('getMaxListeners');
