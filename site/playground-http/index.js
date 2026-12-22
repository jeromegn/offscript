// Bundled into the guest. Request, Response, URL and streams all belong to
// Offscript's script runtime. No socket, browser fetch or DOM is involved.
const MAX_BYTES = 64 * 1024;

// Check the limit while pulling. Calling response.text() first would let an
// unbounded stream fill the guest heap before the output limit could fire.
async function readText(stream) {
  const reader = stream.getReader();
  const decoder = new TextDecoder();
  const options = { stream: true };
  const chunks = [];
  let size = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (!(value instanceof Uint8Array)) {
        throw new TypeError('HTTP response streams must yield Uint8Array chunks.');
      }
      size += value.byteLength;
      if (size > MAX_BYTES) throw new RangeError('HTTP response exceeded 64 KiB.');
      if (value.byteLength) chunks.push(decoder.decode(value, options));
    }
    const tail = decoder.decode();
    if (tail) chunks.push(tail);
    return chunks.length === 1 ? chunks[0] : chunks.join('');
  } catch (error) {
    // A custom cancel hook can reject or stay pending. Preserve the read error.
    reader.cancel(error).catch(() => {});
    throw error;
  } finally {
    reader.releaseLock();
  }
}

function invoke(app, request) {
  if (app && typeof app.fetch === 'function') return app.fetch(request);
  if (typeof app === 'function') return app(request);
  throw new TypeError('Export a default function or an object with a fetch method.');
}

// Offscript's fetch transport passes flat header pairs and byte streams.
// Leave signal propagation, aborts and response consumption to the runtime.
export function mount(app) {
  JAWSM.setFetchHandler(record => {
    if (new URL(record.url).origin !== 'http://127.0.0.1:8081') {
      throw new TypeError('The playground upstream only serves http://127.0.0.1:8081.');
    }
    return forward(app, record);
  });
}

async function forward(app, {url, method, headers, body, signal}) {
  const pairs = [];
  for (let i = 0; i < headers.length; i += 2) pairs.push([headers[i], headers[i + 1]]);
  const request = new Request(url, {method, headers: pairs, body, signal, duplex: 'half'});
  const response = await invoke(app, request);
  if (!(response instanceof Response)) throw new TypeError('The upstream must return a Response.');
  const fields = [];
  response.headers.forEach((value, name) => fields.push(name, value));
  return {status: response.status, statusText: response.statusText, headers: fields, body: response.body};
}

export async function dispatch(app, input) {
  const url = new URL(input.url || '/', 'http://127.0.0.1:8000/');
  if (url.protocol !== 'http:' && url.protocol !== 'https:') {
    throw new TypeError('Enter a path or an HTTP or HTTPS URL.');
  }
  url.hash = '';
  const method = (input.method || 'GET').toUpperCase();
  const request = new Request(url.href, {
    method,
    headers: input.headers,
    body: method === 'GET' || method === 'HEAD' ? undefined : input.body,
  });

  const response = await invoke(app, request);
  if (!(response instanceof Response) || response.status === 0) {
    throw new TypeError('The HTTP handler must return a Response.');
  }

  const headers = Object.create(null);
  let headerBytes = 0;
  response.headers.forEach((value, name) => {
    // Fetch header fields are byte strings. Count ": " and CRLF per field.
    headerBytes += name.length + value.length + 4;
    if (headerBytes > MAX_BYTES) throw new RangeError('HTTP headers exceeded 64 KiB.');
    // Preserve separate Set-Cookie lines in the text display.
    headers[name] = headers[name] === undefined ? value : headers[name] + '\n' + value;
  });
  let body = '';
  const stream = response.body;
  if (stream) {
    if (method === 'HEAD') stream.cancel().catch(() => {});
    else body = await readText(stream);
  }
  return { status: response.status, headers, body };
}
