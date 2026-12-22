// Every project gets a fresh interpreter and its own arguments and environment.
export const env = Object.create(null);
export const argv = [];
export const execPath = '/offscript';
export const argv0 = execPath;
export const platform = 'linux';
export const arch = 'wasm32';
export const cwd = () => '/work';
export const nextTick = (callback, ...args) => queueMicrotask(() => callback(...args));

export default { env, argv, execPath, argv0, platform, arch, cwd, nextTick };
