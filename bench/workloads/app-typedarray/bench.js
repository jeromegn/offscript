// app-typedarray: numeric kernels the way page code writes them for canvas
// ImageData, WebGL-ish buffers and binary formats. Uint8ClampedArray image
// processing on a 512x512 RGBA frame, Float64Array matrix multiply, Uint32
// hashing (murmur3, table-driven CRC32) and DataView record parsing/writing.
var __bench = (function () {
  var W = 512, H = 512;
  var src, matA, matB, bytes, recordBuf, crcTable;

  function makeRng(seed) {
    var s = seed >>> 0;
    return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; };
  }
  // digest of a typed array's exact bytes (works for every element type)
  function hashBytes(ta) {
    var u8 = new Uint8Array(ta.buffer, ta.byteOffset, ta.byteLength), h = 2166136261;
    for (var i = 0; i < u8.length; i += 7) h = Math.imul(h ^ u8[i], 16777619) >>> 0;
    return h;
  }

  function grayscale(rgba) {
    var n = rgba.length >> 2, out = new Uint8ClampedArray(n);
    for (var i = 0, p = 0; i < n; i++, p += 4) out[i] = (rgba[p] * 77 + rgba[p + 1] * 150 + rgba[p + 2] * 29) >> 8;
    return out;
  }
  // 3x3 convolution (integer kernel, divisor, bias); Uint8ClampedArray clamps stores
  function convolve(gray, w, h, kernel, div, bias) {
    var out = new Uint8ClampedArray(gray.length);
    var offsets = new Int32Array(9), k = 0;
    for (var dy = -1; dy <= 1; dy++) for (var dx = -1; dx <= 1; dx++) offsets[k++] = dy * w + dx;
    for (var y = 1; y < h - 1; y++) {
      for (var x = 1; x < w - 1; x++) {
        var idx = y * w + x, acc = 0;
        for (var t = 0; t < 9; t++) acc += gray[idx + offsets[t]] * kernel[t];
        out[idx] = (acc / div + bias) | 0;
      }
    }
    return out;
  }
  // separable box blur of an RGBA frame with running sums, radius r
  function boxBlur(rgba, w, h, r) {
    var tmp = new Uint8ClampedArray(rgba.length), out = new Uint8ClampedArray(rgba.length);
    var size = 2 * r + 1, x, y, c;
    for (y = 0; y < h; y++) {
      for (c = 0; c < 3; c++) {
        var row = y * w * 4 + c, sum = 0;
        for (x = -r; x <= r; x++) sum += rgba[row + Math.min(Math.max(x, 0), w - 1) * 4];
        for (x = 0; x < w; x++) {
          tmp[row + x * 4] = sum / size;
          sum += rgba[row + Math.min(x + r + 1, w - 1) * 4] - rgba[row + Math.max(x - r, 0) * 4];
        }
      }
    }
    for (x = 0; x < w; x++) {
      for (c = 0; c < 3; c++) {
        var col = x * 4 + c, vsum = 0;
        for (y = -r; y <= r; y++) vsum += tmp[col + Math.min(Math.max(y, 0), h - 1) * w * 4];
        for (y = 0; y < h; y++) {
          out[col + y * w * 4] = vsum / size;
          vsum += tmp[col + Math.min(y + r + 1, h - 1) * w * 4] - tmp[col + Math.max(y - r, 0) * w * 4];
        }
      }
    }
    for (var a = 3; a < out.length; a += 4) out[a] = 255;
    return out;
  }
  function histogramEqualize(gray) {
    var hist = new Uint32Array(256), i;
    for (i = 0; i < gray.length; i++) hist[gray[i]]++;
    var cdf = new Float64Array(256), run = 0, first = -1;
    for (i = 0; i < 256; i++) { run += hist[i]; cdf[i] = run; if (first < 0 && hist[i]) first = i; }
    var lut = new Uint8Array(256), total = gray.length, cmin = cdf[first];
    for (i = 0; i < 256; i++) lut[i] = Math.round((cdf[i] - cmin) / (total - cmin) * 255);
    var out = new Uint8ClampedArray(gray.length);
    for (i = 0; i < gray.length; i++) out[i] = lut[gray[i]];
    return { out: out, hist: hist };
  }

  function matmul(a, b, n) {
    var c = new Float64Array(n * n);
    for (var i = 0; i < n; i++) {
      for (var k = 0; k < n; k++) {
        var aik = a[i * n + k];
        for (var j = 0; j < n; j++) c[i * n + j] += aik * b[k * n + j];
      }
    }
    return c;
  }
  function transpose(a, n) {
    var t = new Float64Array(n * n);
    for (var i = 0; i < n; i++) for (var j = 0; j < n; j++) t[j * n + i] = a[i * n + j];
    return t;
  }

  function murmur3(u8, seed) {
    var h = seed >>> 0, n = u8.length & ~3, i, k;
    for (i = 0; i < n; i += 4) {
      k = u8[i] | (u8[i + 1] << 8) | (u8[i + 2] << 16) | (u8[i + 3] << 24);
      k = Math.imul(k, 0xcc9e2d51); k = (k << 15) | (k >>> 17); k = Math.imul(k, 0x1b873593);
      h ^= k; h = (h << 13) | (h >>> 19); h = (Math.imul(h, 5) + 0xe6546b64) | 0;
    }
    k = 0;
    switch (u8.length & 3) {
      case 3: k ^= u8[n + 2] << 16;
      case 2: k ^= u8[n + 1] << 8;
      case 1: k ^= u8[n]; k = Math.imul(k, 0xcc9e2d51); k = (k << 15) | (k >>> 17); k = Math.imul(k, 0x1b873593); h ^= k;
    }
    h ^= u8.length; h ^= h >>> 16; h = Math.imul(h, 0x85ebca6b); h ^= h >>> 13; h = Math.imul(h, 0xc2b2ae35); h ^= h >>> 16;
    return h >>> 0;
  }
  function crc32(u8) {
    var c = 0xffffffff;
    for (var i = 0; i < u8.length; i++) c = crcTable[(c ^ u8[i]) & 255] ^ (c >>> 8);
    return (c ^ 0xffffffff) >>> 0;
  }

  // record layout: u16 id, u8 flags, i8 delta, f32 weight, f64 value, u32 stamp (big endian), 24 bytes
  var RECORD = 24, COUNT = 4000;
  function writeRecords(view, count) {
    for (var i = 0; i < count; i++) {
      var o = i * RECORD;
      view.setUint16(o, i * 7 & 0xffff, true);
      view.setUint8(o + 2, i & 0x3f);
      view.setInt8(o + 3, (i % 200) - 100);
      view.setFloat32(o + 4, i * 0.25, true);
      view.setFloat64(o + 8, i * 1.5 - 1000, true);
      view.setUint32(o + 16, 1700000000 + i * 37, false);
    }
  }
  function readRecords(view, count) {
    var sum = 0, stamps = 0, flags = 0, out = [];
    for (var i = 0; i < count; i++) {
      var o = i * RECORD;
      var id = view.getUint16(o, true), f = view.getUint8(o + 2), d = view.getInt8(o + 3);
      var wgt = view.getFloat32(o + 4, true), val = view.getFloat64(o + 8, true), st = view.getUint32(o + 16, false);
      sum += id + d + wgt + val;
      stamps ^= st; flags += f;
      if (i % 500 === 0) out.push({ id: id, d: d, wgt: wgt, val: val });
    }
    return { sum: sum, stamps: stamps >>> 0, flags: flags, sample: out };
  }
  function utf8Decode(u8) {
    var s = '', i = 0;
    while (i < u8.length) {
      var c = u8[i++];
      if (c < 0x80) s += String.fromCharCode(c);
      else if (c < 0xe0) s += String.fromCharCode(((c & 31) << 6) | (u8[i++] & 63));
      else s += String.fromCharCode(((c & 15) << 12) | ((u8[i++] & 63) << 6) | (u8[i++] & 63));
    }
    return s;
  }

  return {
    setup: function () {
      var rng = makeRng(8080), i;
      src = new Uint8ClampedArray(W * H * 4);
      for (var y = 0; y < H; y++) for (var x = 0; x < W; x++) {
        var p = (y * W + x) * 4, band = ((x >> 5) + (y >> 5)) & 1, noise = (rng() * 40) | 0;
        src[p] = (x * 255 / W + noise) | 0;
        src[p + 1] = band ? 200 - (y >> 2) : (y >> 1) + noise;
        src[p + 2] = ((x ^ y) & 255);
        src[p + 3] = 255;
      }
      var n = 40;
      matA = new Float64Array(n * n); matB = new Float64Array(n * n);
      for (i = 0; i < n * n; i++) { matA[i] = (i % 13) * 0.5 - 2; matB[i] = ((i * 7) % 11) * 0.25 - 1; }
      bytes = new Uint8Array(1 << 16);
      for (i = 0; i < bytes.length; i++) bytes[i] = (rng() * 256) | 0;
      crcTable = new Uint32Array(256);
      for (i = 0; i < 256; i++) { var c = i; for (var k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; crcTable[i] = c >>> 0; }
      recordBuf = new ArrayBuffer(COUNT * RECORD);
      writeRecords(new DataView(recordBuf), COUNT);
    },
    run: function () {
      var out = {}, i;
      // full-frame grayscale and luma histogram
      var gray = grayscale(src);
      var hist = new Uint32Array(256);
      for (i = 0; i < gray.length; i++) hist[gray[i]]++;
      // region of interest (getImageData-style row copies), filtered and pasted back
      var rx = 128, ry = 232, rw = 256, rh = 48, r, roi = new Uint8ClampedArray(rw * rh * 4);
      for (r = 0; r < rh; r++) roi.set(src.subarray(((ry + r) * W + rx) * 4, ((ry + r) * W + rx + rw) * 4), r * rw * 4);
      var rgray = grayscale(roi);
      var sharp = convolve(rgray, rw, rh, new Int8Array([0, -1, 0, -1, 5, -1, 0, -1, 0]), 1, 0);
      var edges = convolve(rgray, rw, rh, new Int8Array([-1, -1, -1, -1, 8, -1, -1, -1, -1]), 1, 0);
      var blurred = boxBlur(roi, rw, rh, 3);
      var eq = histogramEqualize(sharp);
      var frame = src.slice();
      for (i = 0; i < rw * rh; i++) { var g = eq.out[i], p = i * 4; blurred[p] = (blurred[p] + g) >> 1; blurred[p + 1] = g; blurred[p + 2] = (blurred[p + 2] + edges[i]) >> 1; }
      for (r = 0; r < rh; r++) frame.set(blurred.subarray(r * rw * 4, (r + 1) * rw * 4), ((ry + r) * W + rx) * 4);
      out.image = { gray: gray, hist: hist, sharp: sharp, edges: edges, eq: eq.out, frame: frame };
      // matrices
      var n = 40, prod = matmul(matA, matB, n), prod2 = matmul(prod, transpose(matB, n), n), trace = 0;
      for (i = 0; i < n; i++) trace += prod2[i * n + i];
      out.matrix = { prod: prod, prod2: prod2, trace: trace };
      // hashes over a byte buffer, via subarray views and copies
      var h1 = murmur3(bytes, 0x9747b28c), h2 = murmur3(bytes.subarray(3, 50003), 1), h3 = crc32(bytes), h4 = crc32(bytes.slice(1000, 30000));
      var words = new Uint32Array(bytes.buffer, 0, 2048), acc = 0;
      for (i = 0; i < words.length; i++) acc = (acc ^ Math.imul(words[i], 2654435761)) >>> 0;
      out.hash = [h1, h2, h3, h4, acc].join(',');
      // binary records
      var view = new DataView(recordBuf);
      var parsed = readRecords(view, COUNT);
      var copy = new ArrayBuffer(recordBuf.byteLength);
      writeRecords(new DataView(copy), COUNT);
      var same = hashBytes(new Uint8Array(copy)) === hashBytes(new Uint8Array(recordBuf));
      var text = utf8Decode(new Uint8Array([72, 195, 169, 108, 108, 111, 32, 226, 130, 172, 33]));
      out.records = [parsed.sum, parsed.stamps, parsed.flags, JSON.stringify(parsed.sample), same, text.length, text.charCodeAt(1), text.charCodeAt(7)].join(',');
      // typed array utilities
      var f32 = new Float32Array(600);
      for (i = 0; i < f32.length; i++) f32[i] = Math.fround(Math.sqrt((i * 37) % 1009));
      f32.sort();
      var mapped = f32.map(function (v) { return v * 2; }), filtered = f32.filter(function (v) { return v > 20; });
      out.util = [f32[0], f32[599], mapped.reduce(function (a, b) { return a + b; }, 0), filtered.length, Array.from(f32.subarray(0, 5)).join('/'), f32.indexOf(Math.fround(5))].join(',');
      return out;
    },
    check: function (o) {
      var im = o.image;
      return [hashBytes(im.gray), hashBytes(im.hist), hashBytes(im.sharp), hashBytes(im.edges), hashBytes(im.eq), hashBytes(im.frame), im.hist[0], im.hist[255],
        hashBytes(o.matrix.prod), hashBytes(o.matrix.prod2), o.matrix.trace, o.hash, o.records, o.util].join('|');
    }
  };
})();
