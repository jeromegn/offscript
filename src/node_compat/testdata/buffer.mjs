import { Buffer, Blob as NBlob, isUtf8, isAscii, constants, kMaxLength } from 'node:buffer';
import { Buffer as B2 } from 'buffer';
const out = [];
const p = (...a) => out.push(a.map(x => typeof x === 'bigint' ? x + 'n' : typeof x === 'string' ? x : JSON.stringify(x)).join(' '));
p(Buffer === B2, Buffer === globalThis.Buffer);
p(Buffer.from('héllo🚀').toString('hex'));
for (const enc of ['utf8','hex','base64','base64url','latin1','binary','ascii','utf16le','ucs2','utf-16le','UTF8']) {
  const b = Buffer.from('héllo🚀 wörld', enc === 'hex' ? 'utf8' : enc);
  p(enc, b.length, b.toString('hex'), b.toString(enc));
}
p(Buffer.from('68656c6c6fzz', 'hex').toString(), Buffer.from('6', 'hex').length, Buffer.from('abc', 'hex').toString('hex'));
p(Buffer.from('aGVsbG8gd29ybGQ', 'base64').toString(), Buffer.from('aGVs bG8=\n', 'base64').toString(), Buffer.from('_-8', 'base64').toString('hex'), Buffer.from('+/8', 'base64url').toString('hex'));
const ab = new ArrayBuffer(8); const u = new Uint8Array(ab); u.set([1,2,3,4,5,6,7,8]);
const v = Buffer.from(ab, 2, 3); u[2] = 99; p(v.toString('hex'), v.buffer === ab, v.byteOffset);
p(Buffer.from(new Uint8Array([1,2,3])).toString('hex'), Buffer.from([256, -1, 1.7, '3']).toString('hex'));
p(Buffer.from(Buffer.from('xyz')).toString());
p(Buffer.alloc(5).toString('hex'), Buffer.alloc(5, 'ab').toString(), Buffer.alloc(4, 0x41).toString(), Buffer.alloc(6, 'aGk=', 'base64').toString(), Buffer.allocUnsafe(3).length, Buffer.allocUnsafeSlow(2).length);
p(Buffer.concat([Buffer.from('a'), Buffer.from('bc'), new Uint8Array([100])]).toString(), Buffer.concat([Buffer.from('abcdef')], 3).toString(), Buffer.concat([]).length);
p(Buffer.isBuffer(Buffer.alloc(1)), Buffer.isBuffer(new Uint8Array(1)), Buffer.isEncoding('UTF-8'), Buffer.isEncoding('nope'));
p(Buffer.byteLength('héllo🚀'), Buffer.byteLength('aGVsbG8=', 'base64'), Buffer.byteLength('abcd', 'hex'), Buffer.byteLength('ab', 'utf16le'), Buffer.byteLength(new ArrayBuffer(7)));
p(Buffer.compare(Buffer.from('a'), Buffer.from('b')), Buffer.from('b').compare(Buffer.from('a')), Buffer.from('abc').compare(Buffer.from('xbcx'), 1, 3, 1, 3), Buffer.from('a').equals(Buffer.from('a')));
const src = Buffer.from('hello world'); const dst = Buffer.alloc(8, '.'); p(src.copy(dst, 2, 6), dst.toString());
const s = src.slice(0, 5); s[0] = 72; p(src.toString(), s instanceof Buffer, src.subarray(6).toString(), src.subarray(6) instanceof Buffer, src.slice(-5, -2).toString());
p(src.indexOf('o'), src.indexOf('o', 5), src.lastIndexOf('o'), src.indexOf(Buffer.from('wor')), src.includes('world'), src.indexOf(111), src.indexOf('zz'), src.lastIndexOf('l', -3), src.indexOf(''), src.indexOf('o', -3));
p(Buffer.from([1,2,3,4]).swap16().toString('hex'), Buffer.from([1,2,3,4,5,6,7,8]).swap32().toString('hex'), Buffer.from([1,2,3,4,5,6,7,8]).swap64().toString('hex'));
try { Buffer.from([1,2,3]).swap16(); } catch (e) { p(e.name, e.code, e.message); }
p(Buffer.from('ab').toJSON(), JSON.stringify(Buffer.from([1,2])));
const b = Buffer.alloc(32);
b.writeUInt8(255, 0); b.writeInt8(-2, 1); b.writeUInt16LE(0x1234, 2); b.writeUInt16BE(0x1234, 4); b.writeInt16LE(-2, 6); b.writeInt16BE(-3, 8);
b.writeUInt32LE(0xdeadbeef, 10); b.writeUInt32BE(0xdeadbeef, 14); b.writeInt32LE(-5, 18); b.writeInt32BE(-6, 22);
p(b.toString('hex'));
p(b.readUInt8(0), b.readInt8(1), b.readUInt16LE(2), b.readUInt16BE(4), b.readInt16LE(6), b.readInt16BE(8), b.readUInt32LE(10), b.readUInt32BE(14), b.readInt32LE(18), b.readInt32BE(22), b.readUint32LE(10));
const c = Buffer.alloc(32);
c.writeBigInt64LE(-123456789012345678n, 0); c.writeBigInt64BE(-2n, 8); c.writeBigUInt64LE(2n**64n-1n, 16); c.writeBigUInt64BE(123n, 24);
p(c.toString('hex'), c.readBigInt64LE(0), c.readBigInt64BE(8), c.readBigUInt64LE(16), c.readBigUInt64BE(24), c.readBigUint64LE(16));
const f = Buffer.alloc(24); f.writeFloatLE(1.5, 0); f.writeFloatBE(-2.25, 4); f.writeDoubleLE(Math.PI, 8); f.writeDoubleBE(-1e300, 16);
p(f.toString('hex'), f.readFloatLE(0), f.readFloatBE(4), f.readDoubleLE(8), f.readDoubleBE(16));
const g = Buffer.alloc(12); g.writeIntBE(-0x123456, 0, 3); g.writeUIntLE(0x123456789a, 3, 5); g.writeIntLE(-1, 8, 2); g.writeUIntBE(0xabcd, 10, 2);
p(g.toString('hex'), g.readIntBE(0, 3), g.readUIntLE(3, 5), g.readIntLE(8, 2), g.readUIntBE(10, 2), g.readUIntBE(3, 6), g.readIntLE(0, 6));
try { b.readUInt8(100); } catch (e) { p(e.name, e.code, e.message); }
try { b.writeUInt8(300, 0); } catch (e) { p(e.name, e.code, e.message); }
try { Buffer.alloc(-1); } catch (e) { p(e.name, e.code); }
try { Buffer.from({}); } catch (e) { p(e.name, e.code); }
p(Buffer.from('abc').fill('xy').toString(), Buffer.alloc(5).fill('ab', 1, 4).toString('hex'), Buffer.from('hello').write('XY', 1), Buffer.from('héllo').toString('utf8', 1, 3));
p(isUtf8(Buffer.from('héllo')), isUtf8(Buffer.from([0xff, 0xfe])), isAscii(Buffer.from('abc')), isAscii(Buffer.from('é')));
p(typeof constants.MAX_LENGTH, kMaxLength === constants.MAX_LENGTH, Buffer.poolSize);
p(Buffer.from('€').toString('latin1'), Buffer.from('€', 'latin1').toString('hex'), Buffer.from('ÿĀ', 'ascii').toString('hex'));
p(Buffer.from([0xe2, 0x82]).toString(), Buffer.from([0xff, 0x41, 0xc3]).toString());
p(String(Buffer.from('x')), Buffer.from('abc').readUInt16LE(1), Object.prototype.toString.call(Buffer.from('')));
p(Buffer.from('hello').toString('base64'), Buffer.from('hello').toString('base64url'), Buffer.from([0xfb, 0xff]).toString('base64url'));
p(Buffer.from('abc').entries().next().value, [...Buffer.from('ab').keys()], [...Buffer.from('ab').values()]);
p(Buffer.from('ABC').map(x => x + 1) instanceof Buffer, Buffer.from('ab').reverse().toString());
for (const s of ['hllo wrld', 'héllo wörld', 'hllo🚀wrld', 'hllo€wrld', 'hl.lo', 'aGk=aGk=', 'aG=k', 'aGk', 'a', 'aGVsbG8-_w', 'ab cd\tef\ngh', 'abcd===efgh', 'aG\u0141k', 'aGk\u013dxyz', '\u{1F680}aGk', 'aGVs\u0100bG8', 'aGVs\u203dbG8'])
  for (const e of ['base64', 'base64url']) p(s, e, Buffer.from(s, e).toString('hex'), Buffer.byteLength(s, e), Buffer.alloc(4).write(s, e));
const blob = new Blob([Buffer.from('abc'), 'def']);
blob.text().then(t => { p('blob', t, blob.size, NBlob === Blob, typeof File); 
  return new File([Buffer.from('xyz')], 'f.txt', { type: 'text/plain' }).arrayBuffer(); }).then(a => { p('file', Buffer.from(a).toString()); console.log(out.join('\n')); });
