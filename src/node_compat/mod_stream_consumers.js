// node:stream/consumers — collect a Node Readable, a WHATWG ReadableStream or
// any (async) iterable of chunks into an ArrayBuffer, Blob, Buffer, bytes,
// text or JSON.
//
// Chunks may be strings (UTF-8 encoded), ArrayBuffers or ArrayBuffer views.
// Byte results are assembled with one copy into a single ArrayBuffer; Blob is
// only built when a chunk needs Blob's own conversion (e.g. a Blob chunk).
// Port of Node.js v24 lib/stream/consumers.js semantics. No RegExp is used.

const core = __es.node_core;
const Buffer = core.Buffer;
const isArrayBufferView = ArrayBuffer.isView;
const SAB = typeof SharedArrayBuffer === 'function' ? SharedArrayBuffer : null;

let encoder = null;
function utf8(text) {
  if (encoder === null) encoder = new TextEncoder();
  return encoder.encode(text);
}

// The chunks of `stream` as an async iterable. Node streams and modern web
// streams are async iterable; a web stream without @@asyncIterator is read
// through a reader.
function chunksOf(stream) {
  if (stream != null && typeof stream[Symbol.asyncIterator] !== 'function' &&
      typeof stream[Symbol.iterator] !== 'function' && typeof stream.getReader === 'function') {
    return readerChunks(stream);
  }
  return stream;
}

async function* readerChunks(stream) {
  const reader = stream.getReader();
  let done = false;
  try {
    while (true) {
      const result = await reader.read();
      if (result.done) {
        done = true;
        return;
      }
      yield result.value;
    }
  } finally {
    if (!done) {
      const swallow = () => {};
      reader.cancel().then(swallow, swallow);
    }
    reader.releaseLock();
  }
}

// Bytes of one chunk as a Uint8Array view (strings are UTF-8 encoded), or
// null when Blob must convert it.
function bytesOfChunk(chunk) {
  if (typeof chunk === 'string') return utf8(chunk);
  if (isArrayBufferView(chunk)) return new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength);
  if (chunk instanceof ArrayBuffer || (SAB !== null && chunk instanceof SAB)) return new Uint8Array(chunk);
  return null;
}

async function collect(stream) {
  const parts = [];
  let total = 0;
  let generic = null;
  for await (const chunk of chunksOf(stream)) {
    if (generic !== null) {
      generic.push(chunk);
      continue;
    }
    const bytes = bytesOfChunk(chunk);
    if (bytes === null) {
      generic = parts.slice();
      generic.push(chunk);
      continue;
    }
    parts.push(bytes);
    total += bytes.byteLength;
  }
  if (generic !== null) return { blobParts: generic, parts: null, total: 0 };
  return { blobParts: null, parts, total };
}

async function blob(stream) {
  const chunks = [];
  for await (const chunk of chunksOf(stream)) chunks.push(chunk);
  return new Blob(chunks);
}

async function arrayBuffer(stream) {
  const { blobParts, parts, total } = await collect(stream);
  if (blobParts !== null) return new Blob(blobParts).arrayBuffer();
  const out = new Uint8Array(total);
  let offset = 0;
  for (let i = 0; i < parts.length; i++) {
    out.set(parts[i], offset);
    offset += parts[i].byteLength;
  }
  return out.buffer;
}

async function buffer(stream) {
  return Buffer.from(await arrayBuffer(stream));
}

async function bytes(stream) {
  return new Uint8Array(await arrayBuffer(stream));
}

async function text(stream) {
  const dec = new TextDecoder();
  let str = '';
  for await (const chunk of chunksOf(stream)) {
    if (typeof chunk === 'string') str += chunk;
    else str += dec.decode(chunk, { stream: true });
  }
  // Flush the decoder to ensure all bytes are processed
  str += dec.decode(undefined, { stream: false });
  return str;
}

async function json(stream) {
  const str = await text(stream);
  return JSON.parse(str);
}

const consumers = { arrayBuffer, blob, buffer, bytes, text, json };

export default consumers;
export { arrayBuffer, blob, buffer, bytes, text, json };
