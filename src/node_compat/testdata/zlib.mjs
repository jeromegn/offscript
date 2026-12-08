import zlib from 'node:zlib'; import z2 from 'zlib';
import { gzipSync as gz, constants as zc } from 'node:zlib';
const p = (...a) => console.log(a.map(x => typeof x === 'bigint' ? x + 'n' : JSON.stringify(x)).join(' '));
const err = (f) => { try { f(); return 'no throw'; } catch (e) { return [e.name, e.code, e.errno, e instanceof Error]; } };
const cb = (fn, ...args) => new Promise((r) => fn(...args, (e, v) => r(e ? { error: [e.name, e.code, e.errno] } : v)));
p('identity', zlib === z2, gz === zlib.gzipSync, zc === zlib.constants, zc.Z_BEST_COMPRESSION, zc.BROTLI_PARAM_QUALITY, zc.Z_SYNC_FLUSH, zc.BROTLI_OPERATION_FINISH);
const big = Buffer.alloc(320 * 1024); for (let i = 0; i < big.length; i++) big[i] = (i % 251) ^ ((i >> 10) & 0x7f);
const inputs = { empty: Buffer.alloc(0), small: Buffer.from('hello hello hello zlib'), large: big };
const pairs = [['gzip', 'gunzip'], ['deflate', 'inflate'], ['deflateRaw', 'inflateRaw'], ['gzip', 'unzip'], ['deflate', 'unzip'], ['brotliCompress', 'brotliDecompress']];
for (const [c, d] of pairs) for (const [name, input] of Object.entries(inputs)) {
  const packed = zlib[c + 'Sync'](input);
  const back = zlib[d + 'Sync'](packed);
  const apacked = await cb(zlib[c], input); const aback = await cb(zlib[d], apacked);
  // Compressed bytes of large inputs depend on the encoder (miniz/brotli-rs vs zlib/libbrotli).
  p(c, d, name, back.equals(input), Buffer.isBuffer(packed), aback.equals(input), c.startsWith('brotli') || name === 'large' ? packed.length > 0 : packed.toString('base64').slice(0, 24));
}
// Exact bytes Node.js produces for deterministic streams.
p('gzip bytes', zlib.gzipSync('abc').toString('hex'));
p('deflate bytes', zlib.deflateSync('abc').toString('hex'), zlib.deflateRawSync('abc').toString('hex'));
p('deflate levels', [0, 1, 6, 9].map((level) => zlib.deflateSync(big, { level }).length > 0), zlib.deflateSync('aaaaaaaaaa', { level: 0 }).toString('hex'), zlib.deflateSync('aaaaaaaaaa', { level: 9 }).toString('hex'));
// windowBits only frames the stream here (miniz always uses a 32 KiB window).
p('deflate options', zlib.inflateSync(zlib.deflateSync('abcabc', { windowBits: 9, memLevel: 1, strategy: zc.Z_HUFFMAN_ONLY })).toString());
p('brotli bytes', zlib.brotliDecompressSync(zlib.brotliCompressSync('abc')).toString(), zlib.brotliDecompressSync(zlib.brotliCompressSync('')).length);
p('brotli params', zlib.brotliDecompressSync(zlib.brotliCompressSync(big, { params: { [zc.BROTLI_PARAM_QUALITY]: 1, [zc.BROTLI_PARAM_MODE]: zc.BROTLI_MODE_TEXT, [zc.BROTLI_PARAM_SIZE_HINT]: big.length } })).equals(big),
  zlib.brotliDecompressSync(zlib.brotliCompressSync('aaaaaaaaaaaaaaaaaaaa', { params: { [zc.BROTLI_PARAM_QUALITY]: 11 } })).toString());
p('string input', zlib.inflateSync(zlib.deflateSync('héllo')).toString(), zlib.gunzipSync(zlib.gzipSync(new Uint8Array([1, 2, 3]))).toString('hex'),
  zlib.inflateSync(zlib.deflateSync(new Uint16Array([0x4142]).buffer)).toString());
// Concatenated gzip members.
p('multi member', zlib.gunzipSync(Buffer.concat([zlib.gzipSync('one '), zlib.gzipSync('two')])).toString());
// Bomb protection.
const zeros = Buffer.alloc(1 << 20);
const bombs = { gzip: zlib.gzipSync(zeros), deflate: zlib.deflateSync(zeros), deflateRaw: zlib.deflateRawSync(zeros), brotli: zlib.brotliCompressSync(zeros) };
p('bomb sizes', Object.values(bombs).map((b) => b.length < 4096));
for (const [k, d] of [['gzip', 'gunzip'], ['deflate', 'inflate'], ['deflateRaw', 'inflateRaw'], ['gzip', 'unzip'], ['brotli', 'brotliDecompress']]) {
  p('bomb sync', k, d, err(() => zlib[d + 'Sync'](bombs[k], { maxOutputLength: 4096 })));
  p('bomb async', k, d, await cb(zlib[d], bombs[k], { maxOutputLength: 4096 }));
  p('bomb exact', k, zlib[d + 'Sync'](bombs[k], { maxOutputLength: 1 << 20 }).length);
}
p('maxOutputLength range', err(() => zlib.gunzipSync(bombs.gzip, { maxOutputLength: 0 })));
// Corrupt and truncated input.
const gzipped = zlib.gzipSync('some text to compress, some text to compress');
const flipped = Buffer.from(gzipped); flipped[flipped.length - 6] ^= 0xff;
const crcBad = Buffer.from(gzipped); crcBad[crcBad.length - 8] ^= 1;
p('corrupt', err(() => zlib.gunzipSync(Buffer.from('not compressed data'))), err(() => zlib.inflateSync(Buffer.from([0x78, 0x9c, 0xff, 0xff]))), err(() => zlib.gunzipSync(crcBad)));
p('truncated', err(() => zlib.gunzipSync(gzipped.subarray(0, 10))), err(() => zlib.inflateSync(zlib.deflateSync('abcdefgh').subarray(0, 5))), err(() => zlib.brotliDecompressSync(zlib.brotliCompressSync(big).subarray(0, 50))));
// Brotli error codes name the decoder's internal state; only the class is portable.
p('corrupt async', await cb(zlib.gunzip, Buffer.from('nope nope nope')), await cb(zlib.inflate, Buffer.from([1, 2, 3])), (await cb(zlib.brotliDecompress, Buffer.from([0xff, 0xff, 0xff]))).error[0]);
p('bad args', err(() => zlib.gzipSync(1)), err(() => zlib.deflateSync('x', { level: 10 })), err(() => zlib.deflateSync('x', { windowBits: 2 })));
// Streams.
const collect = (stream, chunks, size = Infinity) => new Promise((resolve, reject) => {
  const out = []; stream.on('data', (c) => out.push(c)); stream.on('end', () => resolve(Buffer.concat(out))); stream.on('error', reject);
  for (const c of chunks) { for (let i = 0; i < c.length; i += size) stream.write(c.subarray(i, i + size)); }
  stream.end();
});
const text = Buffer.from('streaming '.repeat(500));
for (const [c, d] of [['Gzip', 'Gunzip'], ['Deflate', 'Inflate'], ['DeflateRaw', 'InflateRaw'], ['Gzip', 'Unzip'], ['BrotliCompress', 'BrotliDecompress']]) {
  const packed = await collect(zlib['create' + c](), [text, big], 7000);
  const one = await collect(zlib['create' + d](), [packed], 1);
  const multi = await collect(zlib['create' + d](), [packed], 333);
  const whole = Buffer.concat([text, big]);
  p('stream', c, d, one.equals(whole), multi.equals(whole), zlib['create' + c]() instanceof zlib[c], typeof zlib['create' + d]().pipe);
}
p('stream empty', (await collect(zlib.createGunzip(), [await collect(zlib.createGzip(), [])])).length);
{ const s = zlib.createGunzip(); const e = await new Promise((r) => { s.on('error', (e) => r([e.name, e.code, e.errno])); s.on('end', () => r('end')); s.resume(); s.end(Buffer.from('garbage data here!')); }); p('stream error', e); }
// Streams ignore maxOutputLength (it limits the convenience methods only).
{ const s = zlib.createInflate({ maxOutputLength: 100 }); let n = 0; s.on('data', (c) => { n += c.length; }); const e = await new Promise((r) => { s.on('error', (e) => r([e.name, e.code])); s.on('end', () => r('end')); s.end(bombs.deflate); }); p('stream maxOutputLength', e, n); }
// More than 64 MiB through one stream, from 1 MiB members and one large write.
{ const member = zlib.gzipSync(Buffer.alloc(1 << 20, 7)); const g = zlib.createGunzip(); let total = 0, max = 0, bad = 0;
  g.on('data', (c) => { total += c.length; if (c.length > max) max = c.length; for (let i = 0; i < c.length; i += 4096) if (c[i] !== 7) bad++; });
  const r = await new Promise((r) => { g.on('end', () => r('end')); g.on('error', (e) => r(e.code)); g.end(Buffer.concat(Array(72).fill(member))); });
  p('stream > 64 MiB', r, total, max, bad); }
{ const s = zlib.createDeflate(); const parts = []; s.on('data', (c) => parts.push(c));
  s.write('flush me'); await new Promise((r) => s.flush(r)); const flushed = Buffer.concat(parts);
  p('flush', zlib.inflateSync(flushed, { finishFlush: zc.Z_SYNC_FLUSH }).toString()); s.end(); await new Promise((r) => s.on('end', r));
  p('bytesWritten', s.bytesWritten); }
{ const s = zlib.createGzip(); s.close(() => p('close cb')); await new Promise((r) => setTimeout(r, 5)); }
// crc32.
p('crc32', zlib.crc32('hello'), zlib.crc32(Buffer.from('hello')), zlib.crc32('world', zlib.crc32('hello ')), zlib.crc32('hello world'), zlib.crc32(''), zlib.crc32('', 5), zlib.crc32(big), zlib.crc32(new Uint8Array([0xff, 0, 0x80]), 0xffffffff), zlib.crc32('é'));
p('crc32 errors', err(() => zlib.crc32(1)), err(() => zlib.crc32('x', -1)));
// promisified.
const { promisify } = await import('node:util');
p('promisify', (await promisify(zlib.gunzip)(await promisify(zlib.gzip)('via promisify'))).toString());
p('codes', zlib.codes.Z_DATA_ERROR, zlib.codes['-3'], zlib.codes.Z_BUF_ERROR);
