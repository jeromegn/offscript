// node:punycode — RFC 3492 Punycode encoder/decoder.
// Zero RegExp literals (runtime source rule).

const MAX_INT = 2147483647;
const BASE = 36;
const T_MIN = 1;
const T_MAX = 26;
const SKEW = 38;
const DAMP = 700;
const INITIAL_BIAS = 72;
const INITIAL_N = 128;
const DELIMITER = '-';

export const version = '2.1.0';

function rangeError(msg) {
  throw new RangeError(msg);
}

function ucs2decode(str) {
  const out = [];
  let i = 0;
  const len = str.length;
  while (i < len) {
    const value = str.charCodeAt(i++);
    if (value >= 0xd800 && value <= 0xdbff && i < len) {
      const extra = str.charCodeAt(i++);
      if ((extra & 0xfc00) === 0xdc00) {
        out.push(((value & 0x3ff) << 10) + (extra & 0x3ff) + 0x10000);
      } else {
        out.push(value);
        i--;
      }
    } else {
      out.push(value);
    }
  }
  return out;
}

function ucs2encode(codePoints) {
  let out = '';
  for (let i = 0; i < codePoints.length; i++) {
    out += String.fromCodePoint(codePoints[i]);
  }
  return out;
}

export const ucs2 = {
  decode: ucs2decode,
  encode: ucs2encode,
};

function basicToDigit(codePoint) {
  if (codePoint >= 0x30 && codePoint < 0x3a) return 26 + (codePoint - 0x30);
  if (codePoint >= 0x41 && codePoint < 0x5b) return codePoint - 0x41;
  if (codePoint >= 0x61 && codePoint < 0x7b) return codePoint - 0x61;
  return BASE;
}

function digitToBasic(digit) {
  return digit + 22 + 75 * (digit < 26 ? 1 : 0);
}

function adapt(delta, numPoints, firstTime) {
  let d = firstTime ? Math.floor(delta / DAMP) : (delta >> 1);
  d += Math.floor(d / numPoints);
  let k = 0;
  const threshold = ((BASE - T_MIN) * T_MAX) >> 1;
  while (d > threshold) {
    d = Math.floor(d / (BASE - T_MIN));
    k += BASE;
  }
  return Math.floor(k + ((BASE - T_MIN + 1) * d) / (d + SKEW));
}

export function decode(input) {
  const output = [];
  const inputLength = input.length;
  let i = 0;
  let n = INITIAL_N;
  let bias = INITIAL_BIAS;

  let basic = input.lastIndexOf(DELIMITER);
  if (basic < 0) basic = 0;

  for (let j = 0; j < basic; j++) {
    const cp = input.charCodeAt(j);
    if (cp >= 0x80) rangeError('Illegal input >= 0x80 (not a basic code point)');
    output.push(cp);
  }

  for (let index = basic > 0 ? basic + 1 : 0; index < inputLength; ) {
    const oldi = i;
    for (let w = 1, k = BASE; ; k += BASE) {
      if (index >= inputLength) rangeError('Invalid input');
      const digit = basicToDigit(input.charCodeAt(index++));
      if (digit >= BASE) rangeError('Invalid input');
      if (digit > Math.floor((MAX_INT - i) / w)) rangeError('Overflow: input needs wider integers to process');
      i += digit * w;
      const t = k <= bias ? T_MIN : (k >= bias + T_MAX ? T_MAX : k - bias);
      if (digit < t) break;
      const baseMinusT = BASE - t;
      if (w > Math.floor(MAX_INT / baseMinusT)) rangeError('Overflow: input needs wider integers to process');
      w *= baseMinusT;
    }
    const outLen = output.length + 1;
    bias = adapt(i - oldi, outLen, oldi === 0);
    if (Math.floor(i / outLen) > MAX_INT - n) rangeError('Overflow: input needs wider integers to process');
    n += Math.floor(i / outLen);
    i %= outLen;
    output.splice(i++, 0, n);
  }

  return ucs2encode(output);
}

export function encode(input) {
  const output = [];
  const cps = ucs2decode(input);
  const inputLength = cps.length;
  let n = INITIAL_N;
  let delta = 0;
  let bias = INITIAL_BIAS;

  for (let i = 0; i < inputLength; i++) {
    if (cps[i] < 0x80) output.push(String.fromCharCode(cps[i]));
  }

  const basicLength = output.length;
  let handledCPCount = basicLength;
  if (basicLength > 0) output.push(DELIMITER);

  while (handledCPCount < inputLength) {
    let m = MAX_INT;
    for (let i = 0; i < inputLength; i++) {
      if (cps[i] >= n && cps[i] < m) m = cps[i];
    }
    const handledCPCountPlusOne = handledCPCount + 1;
    if (m - n > Math.floor((MAX_INT - delta) / handledCPCountPlusOne)) {
      rangeError('Overflow: input needs wider integers to process');
    }
    delta += (m - n) * handledCPCountPlusOne;
    n = m;

    for (let i = 0; i < inputLength; i++) {
      const currentValue = cps[i];
      if (currentValue < n && ++delta > MAX_INT) {
        rangeError('Overflow: input needs wider integers to process');
      }
      if (currentValue === n) {
        let q = delta;
        for (let k = BASE; ; k += BASE) {
          const t = k <= bias ? T_MIN : (k >= bias + T_MAX ? T_MAX : k - bias);
          if (q < t) break;
          const qMinusT = q - t;
          const baseMinusT = BASE - t;
          output.push(String.fromCharCode(digitToBasic(t + (qMinusT % baseMinusT))));
          q = Math.floor(qMinusT / baseMinusT);
        }
        output.push(String.fromCharCode(digitToBasic(q)));
        bias = adapt(delta, handledCPCountPlusOne, handledCPCount === basicLength);
        delta = 0;
        handledCPCount++;
      }
    }
    delta++;
    n++;
  }

  return output.join('');
}

function hasNonAscii(s) {
  for (let i = 0; i < s.length; i++) {
    if (s.charCodeAt(i) >= 0x80) return true;
  }
  return false;
}

function splitDomainLabels(str) {
  const labels = [];
  let start = 0;
  for (let i = 0; i < str.length; i++) {
    const c = str.charCodeAt(i);
    if (c === 0x2e || c === 0x3002 || c === 0xff0e || c === 0xff61) {
      labels.push(str.slice(start, i));
      start = i + 1;
    }
  }
  labels.push(str.slice(start));
  return labels;
}

function mapDomain(input, fn) {
  const at = input.indexOf('@');
  let prefix = '';
  let domain = input;
  if (at !== -1) {
    prefix = input.slice(0, at + 1);
    domain = input.slice(at + 1);
  }
  const labels = splitDomainLabels(domain);
  for (let i = 0; i < labels.length; i++) {
    labels[i] = fn(labels[i]);
  }
  return prefix + labels.join('.');
}

export function toUnicode(input) {
  return mapDomain(String(input), (label) => {
    const lower = label.toLowerCase();
    return lower.startsWith('xn--') ? decode(lower.slice(4)) : label;
  });
}

export function toASCII(input) {
  return mapDomain(String(input), (label) => {
    return hasNonAscii(label) ? 'xn--' + encode(label) : label;
  });
}

const punycodeExports = {
  version,
  ucs2,
  decode,
  encode,
  toASCII,
  toUnicode,
};

export default punycodeExports;
