import { StringDecoder } from 'node:string_decoder';
import { StringDecoder as S2 } from 'string_decoder';
const out = []; const p = (...a) => out.push(a.map(x => JSON.stringify(x)).join(' '));
p(StringDecoder === S2);
const bytewise = (enc, buf) => { const d = new StringDecoder(enc); const parts = []; for (const b of buf) parts.push(d.write(Buffer.from([b]))); parts.push(d.end()); return parts; };
p(bytewise('utf8', Buffer.from('aé€🚀b')));
p(bytewise('utf8', Buffer.from([0xe2, 0x82, 0x41, 0xf0, 0x9f, 0xff, 0xc3])));
p(bytewise('utf8', Buffer.from([0xf0, 0x9f, 0x9a])));
p(bytewise('utf8', Buffer.from([0xed, 0xa0, 0x80, 0xc0, 0x80, 0xf8])));
p(bytewise('utf16le', Buffer.from('aé🚀', 'utf16le')));
p(bytewise('ucs2', Buffer.from([0x61, 0x00, 0x3d, 0xd8])));
for (const enc of ['base64', 'base64url', 'hex', 'latin1', 'ascii']) {
  const data = Buffer.from('hello world! 🚀');
  for (const step of [1, 2, 3, 4, 5]) {
    const d = new StringDecoder(enc); let s = '';
    for (let i = 0; i < data.length; i += step) s += d.write(data.subarray(i, i + step));
    s += d.end(); p(enc, step, s);
  }
}
const d = new StringDecoder('utf8'); p(d.write(Buffer.from([0xe2])), d.end(Buffer.from([0x82, 0xac])), d.end(), d.encoding);
const d2 = new StringDecoder('utf-16le'); p(d2.encoding, d2.write(Buffer.from([0x61])), d2.write('x'), d2.end(), new StringDecoder().encoding, new StringDecoder('binary').encoding);
try { new StringDecoder('nope'); } catch (e) { p(e.name, e.code, e.message); }
const d3 = new StringDecoder('utf8'); d3.write(Buffer.from([0xf0, 0x9f])); p(d3.lastNeed, d3.lastTotal, d3.lastChar.length);
p(new StringDecoder('base64').end(Buffer.from('ab')), new StringDecoder('utf8').text ? 'text' : 'no');
console.log(out.join('\n'));
