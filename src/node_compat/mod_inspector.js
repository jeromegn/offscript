// Programs can probe for a connected debugger without granting debug access.
export function url() { return undefined; }
export function close() {}

function unavailable() {
  const error = new Error('The inspector is not available in Offscript');
  error.code = 'ERR_INSPECTOR_NOT_AVAILABLE';
  throw error;
}

export function open() { unavailable(); }
export function waitForDebugger() { unavailable(); }
export class Session {
  constructor() { unavailable(); }
}

export default { url, close, open, waitForDebugger, Session };
