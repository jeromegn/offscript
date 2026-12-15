import crypto from 'node:crypto'; import c2 from 'crypto';
import * as ns from 'node:crypto';
const p = (...a) => console.log(a.map(x => typeof x === 'bigint' ? x + 'n' : JSON.stringify(x)).join(' '));
const err = (f) => { try { f(); return 'no throw'; } catch (e) { return [e.name, e.code, e instanceof Error]; } };
const aerr = async (f) => { try { await f(); return 'no throw'; } catch (e) { return [e.name, e.code, e instanceof Error]; } };
p('identity', crypto === c2, ns.default === crypto, ns.createHash === crypto.createHash, crypto.webcrypto === globalThis.crypto, crypto.subtle === globalThis.crypto.subtle);
// Hashes.
for (const alg of ['md5', 'sha1', 'sha256', 'sha384', 'sha512', 'blake2b512', 'sha224', 'sha512-256', 'SHA256', 'RSA-SHA256'])
  p('hash', alg, crypto.createHash(alg).update('hello world').digest('hex'));
p('hash empty', crypto.createHash('sha256').digest('base64'));
const h = crypto.createHash('sha256'); h.update('hel'); h.update(Buffer.from('lo ')); h.update(new Uint8Array([119, 111])); h.update('726c64', 'hex');
const hc = h.copy(); p('multi', h.digest('hex'), hc.update('!').digest('hex'));
p('digest twice', err(() => h.digest()));
p('update after digest', err(() => h.update('x')));
p('unknown', err(() => crypto.createHash('nope')));
p('digest buffer', Buffer.isBuffer(crypto.createHash('md5').update('a').digest()), crypto.createHash('md5').update('a').digest().length);
p('base64url', crypto.createHash('sha1').update('x').digest('base64url'));
p('latin1 enc', crypto.createHash('md5').update('héllo', 'latin1').digest('hex'), crypto.createHash('md5').update('héllo').digest('hex'));
const big = Buffer.alloc(300 * 1024 + 17); for (let i = 0; i < big.length; i++) big[i] = (i * 31 + 7) & 255;
p('big', crypto.createHash('sha256').update(big).digest('hex'), crypto.createHash('sha1').update(big.subarray(5, 200000)).digest('hex'));
const chunked = crypto.createHash('sha512'); for (let i = 0; i < big.length; i += 4093) chunked.update(big.subarray(i, i + 4093));
p('chunked', chunked.digest('hex') === crypto.createHash('sha512').update(big).digest('hex'));
p('one-shot', crypto.hash('sha1', 'abc'), crypto.hash('md5', Buffer.from('abc'), 'base64'), crypto.hash('sha256', 'abc', 'buffer').length);
p('getHashes', crypto.getHashes().includes('sha256'), crypto.getHashes().includes('md5'), crypto.getCiphers().includes('aes-256-gcm'), crypto.getCurves().includes('prime256v1'));
// Hmac.
p('hmac', crypto.createHmac('sha256', 'key').update('The quick brown fox jumps over the lazy dog').digest('hex'));
p('hmac md5', crypto.createHmac('md5', Buffer.from('key')).update('a').update('b').digest('base64'));
p('hmac sha512 long key', crypto.createHmac('sha512', 'k'.repeat(300)).update(big).digest('hex').slice(0, 32));
const sk = crypto.createSecretKey(Buffer.from('key'));
p('hmac KeyObject', crypto.createHmac('sha256', sk).update('The quick brown fox jumps over the lazy dog').digest('hex'));
p('secret key', sk.type, sk.symmetricKeySize, sk.export().toString(), sk.export({ format: 'jwk' }), sk.equals(crypto.createSecretKey('key', 'utf8')));
// Random.
const rb = crypto.randomBytes(16); p('randomBytes', Buffer.isBuffer(rb), rb.length);
const rbcb = await new Promise((r, j) => crypto.randomBytes(8, (e, b) => e ? j(e) : r(b))); p('randomBytes cb', rbcb.length);
const fill = Buffer.alloc(32); p('randomFillSync', crypto.randomFillSync(fill) === fill, crypto.randomFillSync(new Uint32Array(4), 1, 2).length);
const filled = await new Promise((r) => crypto.randomFill(new Uint8Array(10), (e, b) => r(b))); p('randomFill', filled.length);
const v4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const uuid = crypto.randomUUID();
p('uuid', v4.test(uuid));
const web = crypto.webcrypto;
Object.defineProperty(web, 'randomUUID', {configurable: true, value() { throw Error('replaced'); }});
try {
  const fresh = crypto.randomUUID({disableEntropyCache: true});
  const normal = ns.randomUUID({disableEntropyCache: false});
  p('uuid options', v4.test(fresh), v4.test(normal), new Set([uuid, fresh, normal]).size);
  p('uuid errors', err(() => crypto.randomUUID({disableEntropyCache: 1})));
} finally {
  delete web.randomUUID;
}
let ri = true; for (let i = 0; i < 200; i++) { const v = crypto.randomInt(3, 7); ri &&= Number.isInteger(v) && v >= 3 && v < 7; } p('randomInt', ri, crypto.randomInt(1) === 0);
const ricb = await new Promise((r) => crypto.randomInt(10, (e, n) => r(n))); p('randomInt cb', ricb >= 0 && ricb < 10);
p('randomInt errors', err(() => crypto.randomInt(5, 5)), err(() => crypto.randomInt(1.5)));
const grv = crypto.getRandomValues(new Uint8Array(4)); p('getRandomValues', grv.length, grv instanceof Uint8Array);
p('randomBytes errors', err(() => crypto.randomBytes(-1)), err(() => crypto.randomBytes('x')));
// timingSafeEqual.
p('tse', crypto.timingSafeEqual(Buffer.from('abc'), Buffer.from('abc')), crypto.timingSafeEqual(Buffer.from('abc'), Buffer.from('abd')),
  err(() => crypto.timingSafeEqual(Buffer.from('a'), Buffer.from('ab'))), crypto.timingSafeEqual(new Uint16Array([1]), new Uint8Array([1, 0])));
// KDFs.
p('pbkdf2Sync', crypto.pbkdf2Sync('password', 'salt', 1, 20, 'sha1').toString('hex'), crypto.pbkdf2Sync('password', 'salt', 4096, 32, 'sha256').toString('hex'));
p('pbkdf2', (await new Promise((r, j) => crypto.pbkdf2('passwordPASSWORDpassword', 'saltSALTsaltSALTsaltSALTsaltSALTsalt', 4096, 25, 'sha1', (e, k) => e ? j(e) : r(k)))).toString('hex'));
p('pbkdf2 errors', err(() => crypto.pbkdf2Sync('p', 's', 0, 10, 'sha1')), err(() => crypto.pbkdf2Sync('p', 's', 1, 10, 'nope')));
p('scryptSync', crypto.scryptSync('', '', 64, { N: 16, r: 1, p: 1 }).toString('hex'));
p('scrypt rfc2', crypto.scryptSync('password', 'NaCl', 64, { N: 1024, r: 8, p: 16 }).toString('hex'));
p('scrypt cb', (await new Promise((r, j) => crypto.scrypt('pleaseletmein', 'SodiumChloride', 16, { cost: 16384, blockSize: 8, parallelization: 1 }, (e, k) => e ? j(e) : r(k)))).toString('hex'));
p('scrypt maxmem', err(() => crypto.scryptSync('p', 's', 16, { N: 16384, r: 8, p: 1, maxmem: 1024 })));
const smm = await new Promise((r) => { try { crypto.scrypt('p', 's', 16, { N: 16384, r: 8, maxmem: 1024 }, (e) => r(e ? [e.name, e.code] : 'ok')); } catch (e) { r(['sync', e.name, e.code]); } }); p('scrypt maxmem cb', smm);
p('scrypt bad N', err(() => crypto.scryptSync('p', 's', 16, { N: 3 })));
p('hkdfSync', Buffer.from(crypto.hkdfSync('sha256', Buffer.from('0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b', 'hex'), Buffer.from('000102030405060708090a0b0c', 'hex'), Buffer.from('f0f1f2f3f4f5f6f7f8f9', 'hex'), 42)).toString('hex'));
const hk = await new Promise((r) => crypto.hkdf('sha512', 'key', 'salt', 'info', 16, (e, k) => r(k))); p('hkdf', hk instanceof ArrayBuffer, Buffer.from(hk).toString('hex'));
p('hkdf errors', err(() => crypto.hkdfSync('sha256', 'k', 's', 'i', 255 * 32 + 1)));
// Ciphers.
const key32 = Buffer.alloc(32, 7), key16 = Buffer.alloc(16, 9), iv12 = Buffer.alloc(12, 1), iv16 = Buffer.alloc(16, 2);
const gcm = (alg, key) => {
  const c = crypto.createCipheriv(alg, key, iv12); c.setAAD(Buffer.from('header'));
  const ct = Buffer.concat([c.update('secret message', 'utf8'), c.final()]); const tag = c.getAuthTag();
  const d = crypto.createDecipheriv(alg, key, iv12); d.setAAD(Buffer.from('header')); d.setAuthTag(tag);
  const pt = Buffer.concat([d.update(ct), d.final()]).toString();
  const bad = (mut) => { const d2 = crypto.createDecipheriv(alg, key, iv12); d2.setAAD(Buffer.from('header'));
    const [c2, t2] = mut(Buffer.from(ct), Buffer.from(tag)); d2.setAuthTag(t2); d2.update(c2);
    try { d2.final(); return 'accepted'; } catch (e) { return [e.constructor.name, e.message, e.code]; } };
  p(alg, ct.toString('hex'), tag.toString('hex'), pt, bad((c, t) => { c[0] ^= 1; return [c, t]; }), bad((c, t) => { t[3] ^= 1; return [c, t]; }));
};
gcm('aes-256-gcm', key32); gcm('aes-128-gcm', key16);
{ const c = crypto.createCipheriv('aes-256-gcm', key32, iv12, { authTagLength: 12 }); c.update('x'); c.final(); p('gcm short tag', c.getAuthTag().length); }
{ const c = crypto.createCipheriv('aes-256-gcm', key32, iv12); p('tag before final', err(() => c.getAuthTag())); }
const cbc = (alg, key) => {
  const c = crypto.createCipheriv(alg, key, iv16);
  const parts = [c.update('0123456789'), c.update('abcdefghijklmnopqrstuvwxyz', 'utf8', 'hex'), c.final('hex')];
  const ct = Buffer.concat([parts[0], Buffer.from(parts[1], 'hex'), Buffer.from(parts[2], 'hex')]);
  const d = crypto.createDecipheriv(alg, key, iv16);
  let pt = ''; for (let i = 0; i < ct.length; i += 5) pt += d.update(ct.subarray(i, i + 5), undefined, 'utf8'); pt += d.final('utf8');
  p(alg, ct.toString('hex'), pt);
};
cbc('aes-256-cbc', key32); cbc('aes-128-cbc', key16);
{ const c = crypto.createCipheriv('aes-256-cbc', key32, iv16).setAutoPadding(false);
  const ct = Buffer.concat([c.update(Buffer.alloc(32, 65)), c.final()]);
  const d = crypto.createDecipheriv('aes-256-cbc', key32, iv16); d.setAutoPadding(false);
  p('nopad', ct.length, Buffer.concat([d.update(ct), d.final()]).toString());
  const c2 = crypto.createCipheriv('aes-256-cbc', key32, iv16); c2.setAutoPadding(false); c2.update('abc');
  p('nopad partial', err(() => c2.final()));
  const d2 = crypto.createDecipheriv('aes-256-cbc', key32, iv16); d2.update(Buffer.alloc(16, 1));
  p('bad padding', err(() => d2.final())); }
{ const c = crypto.createCipheriv('aes-256-ctr', key32, iv16); const ct = Buffer.concat([c.update('counter mode text!'), c.final()]);
  const d = crypto.createDecipheriv('aes-256-ctr', key32, iv16); p('aes-256-ctr', ct.toString('hex'), Buffer.concat([d.update(ct), d.final()]).toString()); }
{ const c = crypto.createCipheriv('chacha20-poly1305', key32, iv12, { authTagLength: 16 }); c.setAAD(Buffer.from('aad'), { plaintextLength: 5 });
  const ct = Buffer.concat([c.update('hello'), c.final()]); const tag = c.getAuthTag();
  const d = crypto.createDecipheriv('chacha20-poly1305', key32, iv12, { authTagLength: 16 }); d.setAAD(Buffer.from('aad'), { plaintextLength: 5 }); d.setAuthTag(tag);
  const pt = Buffer.concat([d.update(ct), d.final()]).toString();
  const d2 = crypto.createDecipheriv('chacha20-poly1305', key32, iv12, { authTagLength: 16 }); d2.setAAD(Buffer.from('aad'), { plaintextLength: 5 });
  const t2 = Buffer.from(tag); t2[0] ^= 0x80; d2.setAuthTag(t2); d2.update(ct);
  let bad; try { d2.final(); bad = 'accepted'; } catch (e) { bad = [e.constructor.name, e.message]; }
  p('chacha20-poly1305', ct.toString('hex'), tag.toString('hex'), pt, bad); }
p('cipher errors', err(() => crypto.createCipheriv('aes-256-cbc', key16, iv16)), err(() => crypto.createCipheriv('aes-256-cbc', key32, iv12)), err(() => crypto.createCipheriv('nope-cipher', key32, iv16)));
// Keys and signatures.
const msg = Buffer.from('message to sign');
const rsa = crypto.generateKeyPairSync('rsa', { modulusLength: 2048 });
p('rsa', rsa.publicKey.type, rsa.privateKey.type, rsa.publicKey.asymmetricKeyType, rsa.publicKey.asymmetricKeyDetails.modulusLength, rsa.publicKey.asymmetricKeyDetails.publicExponent);
const rsaPem = rsa.publicKey.export({ type: 'spki', format: 'pem' }); p('rsa pem', rsaPem.startsWith('-----BEGIN PUBLIC KEY-----\n'), rsaPem.endsWith('-----END PUBLIC KEY-----\n'));
const rsaPrivPem = rsa.privateKey.export({ type: 'pkcs8', format: 'pem' }); p('rsa pkcs8', rsaPrivPem.startsWith('-----BEGIN PRIVATE KEY-----'));
const rsaPkcs1 = rsa.privateKey.export({ type: 'pkcs1', format: 'pem' }); p('rsa pkcs1', rsaPkcs1.startsWith('-----BEGIN RSA PRIVATE KEY-----'));
const rsaDer = rsa.publicKey.export({ type: 'spki', format: 'der' }); p('rsa der', Buffer.isBuffer(rsaDer), rsaDer[0]);
const rsaJwk = rsa.privateKey.export({ format: 'jwk' }); p('rsa jwk', Object.keys(rsaJwk).sort(), rsaJwk.kty, rsaJwk.e);
const rsaPub2 = crypto.createPublicKey(rsaPem), rsaPub3 = crypto.createPublicKey({ key: rsaDer, format: 'der', type: 'spki' }), rsaPub4 = crypto.createPublicKey({ key: rsaJwk, format: 'jwk' });
const rsaPriv2 = crypto.createPrivateKey(rsaPrivPem), rsaPriv3 = crypto.createPrivateKey(rsaPkcs1), rsaPriv4 = crypto.createPrivateKey({ key: rsaJwk, format: 'jwk' });
p('rsa reimport', rsaPub2.equals(rsa.publicKey), rsaPub3.equals(rsa.publicKey), rsaPub4.equals(rsa.publicKey), rsaPriv2.equals(rsa.privateKey), rsaPriv3.equals(rsa.privateKey), rsaPriv4.equals(rsa.privateKey), crypto.createPublicKey(rsa.privateKey).equals(rsa.publicKey));
{ const s = crypto.createSign('SHA256'); s.update('message '); s.update('to sign'); const sig = s.sign(rsa.privateKey);
  const v = crypto.createVerify('sha256'); v.update(msg); p('rsa pkcs1 sign', sig.length, v.verify(rsa.publicKey, sig), crypto.verify('sha256', Buffer.from('x'), rsaPem, sig));
  p('rsa pkcs1 deterministic', crypto.sign('sha256', msg, rsaPrivPem).equals(sig));
  const pss = crypto.sign('sha256', msg, { key: rsa.privateKey, padding: crypto.constants.RSA_PKCS1_PSS_PADDING, saltLength: 32 });
  p('rsa pss', pss.length, crypto.verify('sha256', msg, { key: rsa.publicKey, padding: crypto.constants.RSA_PKCS1_PSS_PADDING, saltLength: 32 }, pss),
    crypto.verify('sha256', msg, rsa.publicKey, pss)); 
  p('sign hex', typeof crypto.createSign('sha256').update('x').sign(rsaPrivPem, 'hex')); }
for (const curve of ['P-256', 'P-384', 'prime256v1', 'secp384r1']) {
  const ec = crypto.generateKeyPairSync('ec', { namedCurve: curve });
  const pem = ec.publicKey.export({ type: 'spki', format: 'pem' }), der = ec.privateKey.export({ type: 'pkcs8', format: 'der' }), sec1 = ec.privateKey.export({ type: 'sec1', format: 'pem' });
  const jwk = ec.privateKey.export({ format: 'jwk' });
  const sig = crypto.sign('sha256', msg, ec.privateKey), sigP = crypto.sign('sha256', msg, { key: ec.privateKey, dsaEncoding: 'ieee-p1363' });
  p('ec', curve, ec.publicKey.asymmetricKeyType, ec.publicKey.asymmetricKeyDetails, jwk.crv, Object.keys(jwk).sort(), sec1.startsWith('-----BEGIN EC PRIVATE KEY-----'), sig[0], sigP.length,
    crypto.verify('sha256', msg, pem, sig), crypto.verify('sha256', msg, { key: ec.publicKey, dsaEncoding: 'ieee-p1363' }, sigP), crypto.verify('sha256', msg, ec.publicKey, sigP),
    crypto.createPrivateKey({ key: der, format: 'der', type: 'pkcs8' }).equals(ec.privateKey), crypto.createPrivateKey(sec1).equals(ec.privateKey), crypto.createPublicKey({ key: jwk, format: 'jwk' }).equals(ec.publicKey),
    crypto.createVerify('sha256').update(msg).verify(ec.publicKey, crypto.createSign('sha256').update(msg).sign(ec.privateKey)));
}
const ed = crypto.generateKeyPairSync('ed25519');
{ const sig = crypto.sign(null, msg, ed.privateKey); const pem = ed.publicKey.export({ type: 'spki', format: 'pem' }); const jwk = ed.privateKey.export({ format: 'jwk' });
  p('ed25519', ed.publicKey.asymmetricKeyType, sig.length, crypto.verify(null, msg, ed.publicKey, sig), crypto.verify(undefined, Buffer.from('other'), pem, sig),
    crypto.sign(null, msg, ed.privateKey).equals(sig), jwk.crv, jwk.kty, Object.keys(jwk).sort(), crypto.createPrivateKey({ key: jwk, format: 'jwk' }).equals(ed.privateKey),
    crypto.createPublicKey(pem).equals(ed.publicKey), ed.privateKey.export({ type: 'pkcs8', format: 'der' }).length, ed.publicKey.export({ type: 'spki', format: 'der' }).length); }
// RFC 8032 test 1.
{ const priv = crypto.createPrivateKey({ key: { kty: 'OKP', crv: 'Ed25519', d: Buffer.from('9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60', 'hex').toString('base64url'), x: Buffer.from('d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a', 'hex').toString('base64url') }, format: 'jwk' });
  p('ed25519 rfc8032', crypto.sign(null, Buffer.alloc(0), priv).toString('hex')); }
const xa = crypto.generateKeyPairSync('x25519'), xb = crypto.generateKeyPairSync('x25519');
{ const s1 = crypto.diffieHellman({ privateKey: xa.privateKey, publicKey: xb.publicKey }), s2 = crypto.diffieHellman({ privateKey: xb.privateKey, publicKey: xa.publicKey });
  const jwk = xa.publicKey.export({ format: 'jwk' });
  p('x25519', xa.publicKey.asymmetricKeyType, s1.length, s1.equals(s2), jwk.crv, crypto.createPublicKey({ key: jwk, format: 'jwk' }).equals(xa.publicKey),
    crypto.createPrivateKey(xa.privateKey.export({ type: 'pkcs8', format: 'pem' })).equals(xa.privateKey)); }
{ const a = crypto.generateKeyPairSync('ec', { namedCurve: 'P-256' }), b = crypto.generateKeyPairSync('ec', { namedCurve: 'P-256' });
  p('ecdh', crypto.diffieHellman({ privateKey: a.privateKey, publicKey: b.publicKey }).equals(crypto.diffieHellman({ privateKey: b.privateKey, publicKey: a.publicKey }))); }
{ const kp = crypto.generateKeyPairSync('ec', { namedCurve: 'P-256', publicKeyEncoding: { type: 'spki', format: 'pem' }, privateKeyEncoding: { type: 'pkcs8', format: 'pem' } });
  p('encoded pair', typeof kp.publicKey, typeof kp.privateKey, kp.privateKey.startsWith('-----BEGIN PRIVATE KEY-----')); }
const agen = await new Promise((r, j) => crypto.generateKeyPair('ed25519', {}, (e, pub, priv) => e ? j(e) : r([pub.type, priv.type]))); p('generateKeyPair cb', agen);
p('key errors', err(() => crypto.createPublicKey('not a key')), err(() => crypto.createPrivateKey({ key: {}, format: 'jwk' })));
p('KeyObject', ed.publicKey instanceof crypto.KeyObject, sk instanceof crypto.KeyObject, typeof crypto.KeyObject.from);
const gk = crypto.generateKeySync('hmac', { length: 128 }); p('generateKeySync', gk.type, gk.symmetricKeySize);
// Web Crypto is the same object.
const wk = await crypto.subtle.digest('SHA-256', new TextEncoder().encode('abc')); p('subtle digest', Buffer.from(wk).toString('hex'));
const ck = await crypto.webcrypto.subtle.generateKey({ name: 'HMAC', hash: 'SHA-256' }, true, ['sign']);
const kfo = crypto.KeyObject.from(ck); p('KeyObject.from', kfo.type, kfo.symmetricKeySize);

