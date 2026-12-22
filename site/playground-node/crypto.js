// Digest-only browser adapter. No keys, secure randomness or host calls.
import { sha256 } from './vendor/sha256.js';
import { Buffer } from './buffer.js';

export function createHash(name) {
  if (name.toLowerCase().replace('-', '') !== 'sha256') {
    throw new Error('Only SHA-256 is available in the playground');
  }
  const hash = sha256.create();
  return {
    update(input, encoding) {
      if (typeof input === 'string') input = Buffer.from(input, encoding);
      if (!ArrayBuffer.isView(input)) throw new TypeError('Expected a string or byte view');
      hash.update(new Uint8Array(input.buffer, input.byteOffset, input.byteLength));
      return this;
    },
    digest(encoding) {
      const bytes = Buffer.from(hash.digest());
      return encoding ? bytes.toString(encoding) : bytes;
    },
  };
}

export default { createHash };
