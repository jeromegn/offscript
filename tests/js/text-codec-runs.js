// ASCII block boundaries in GC, linear, resizable, wide and offset views.
(function () {
  const enc = new TextEncoder();
  let cases = 0;
  function check(value) { if (!value) throw new Error('codec run boundary ' + cases); }
  function roundTrip(text, view) {
    const bytes = enc.encode(text);
    view.set(bytes);
    check(new TextDecoder().decode(view.subarray(0, bytes.length)) === text);
    check(new TextDecoder().decode(new DataView(view.buffer, view.byteOffset, bytes.length)) === text);
    const result = enc.encodeInto(text, view);
    check(result.read === text.length && result.written === bytes.length);
    check(new TextDecoder().decode(view.subarray(0, result.written)) === text);
    cases++;
  }
  for (const run of [0, 1, 7, 8, 15, 16, 17, 31, 32, 33, 63, 64, 65, 1023]) {
    for (const tail of ['', 'é', '中', '😀', 'é中😀']) {
      const text = 'a'.repeat(run) + tail + 'z'.repeat(run + 1);
      const bytes = enc.encode(text);
      for (const offset of [0, 1, 3, 15, 17]) {
        for (const buffer of [new ArrayBuffer(bytes.length + offset + 2),
                              new ArrayBuffer(262144 + bytes.length + offset),
                              new ArrayBuffer(bytes.length + offset + 2, {maxByteLength: bytes.length + offset + 18})]) {
          roundTrip(text, new Uint8Array(buffer, offset, bytes.length));
        }
      }
      // Streaming splits occur both within runs and within UTF-8 sequences.
      for (const at of [0, 1, 7, 8, 15, 16, run, run + 1, run + 2, bytes.length - 1, bytes.length]) {
        if (at < 0 || at > bytes.length) continue;
        const decoder = new TextDecoder();
        check(decoder.decode(bytes.subarray(0, at), {stream:true}) + decoder.decode(bytes.subarray(at)) === text);
        cases++;
      }
    }
  }
  const external = typeof externalBuffer === 'undefined' ? new ArrayBuffer(65536) : externalBuffer;
  for (const run of [7, 8, 15, 16, 17, 31, 32, 33, 63, 64, 65, 1023]) {
    const text = 'a'.repeat(run) + 'é中😀' + 'z'.repeat(run + 1);
    for (const offset of [1, 3, 15, 17]) {
      roundTrip(text, new Uint8Array(external, offset, enc.encode(text).length));
    }
  }
  // Short ASCII runs sit inside large buffers. An incomplete final scalar
  // must leave both the input and destination at the preceding boundary.
  for (const run of [2, 4, 8, 12, 15]) {
    for (const [tail, width] of [['é', 2], ['中', 3], ['😀', 4]]) {
      const text = ('a'.repeat(run) + tail).repeat(10);
      const length = (run + width) * 10;
      const view = new Uint8Array(external, 17, length);
      roundTrip(text, view);
      view.fill(77);
      const result = enc.encodeInto(text, view.subarray(0, length - 1));
      check(result.read === text.length - tail.length && result.written === length - width);
      check(new TextDecoder().decode(view.subarray(0, result.written)) === text.slice(0, result.read));
      for (let i = result.written; i < length; i++) check(view[i] === 77);
      cases++;
    }
  }
  for (const words of [new Uint32Array([0x61616161, 0x61616161, 0x61616161, 0x61616161, 0x61a9c361]),
                       new Float64Array([0, 0, 0, 0])]) {
    const copy = new Uint8Array(words.byteLength);
    // Reading this view in JS would materialize Offscript's wide storage. Decode
    // first, so the decoder's own byte-range snapshot is exercised.
    const actual = new TextDecoder().decode(new DataView(words.buffer, 1, words.byteLength - 2));
    copy.set(new Uint8Array(words.buffer));
    check(actual === new TextDecoder().decode(copy.subarray(1, copy.length - 1)));
    cases++;
  }
  // Every destination limit around a long ASCII run and a scalar boundary.
  const text = 'a'.repeat(31) + 'é中😀' + 'z'.repeat(33), bytes = enc.encode(text);
  for (let size = 0; size <= bytes.length; size++) {
    const destination = new Uint8Array(size);
    const result = enc.encodeInto(text, destination);
    check(result.written <= size && result.read <= text.length);
    check(new TextDecoder('utf8', {fatal:true}).decode(destination.subarray(0, result.written)) === text.slice(0, result.read));
    cases++;
  }
  // A failed validation can leave a long ASCII prefix in the scratch array.
  // Continue after malformed and split scalars in both storage representations.
  const longRun = 'x'.repeat(4097);
  for (const storage of [new ArrayBuffer(16384), new ArrayBuffer(262144),
                         new ArrayBuffer(16384, {maxByteLength: 32768})]) {
    for (const [prefix, middle, decoded] of [
      [[0xf0], [0x9f,0x9a,0x80], '🚀'],
      [[0xf0,0x9f,0x9a], [0x80], '🚀'],
      [[0xc3], [0xa9], 'é'],
      [[0xef,0xbb], [0xbf], ''],
      [[0xe0], [0x80,0x80], '���'],
      [[0xf4,0x8f,0xbf], [], '�'],
      [[], [0xed,0xa0,0x80], '���'],
      [[], [0xff], '�'],
    ]) {
      const decoder = new TextDecoder();
      check(decoder.decode(Uint8Array.from(prefix), {stream:true}) === '');
      const bytes = new Uint8Array(storage, 17, middle.length + longRun.length);
      bytes.fill(120);
      bytes.set(middle);
      check(decoder.decode(bytes) === decoded + longRun);
      cases++;
    }
    for (const suffix of [new Uint8Array([0xff]), new Uint8Array([0xe2, 0x98])]) {
      const bytes = new Uint8Array(storage, 3, longRun.length + suffix.length);
      bytes.fill(120);
      bytes.set(suffix, longRun.length);
      const decoder = new TextDecoder();
      check(decoder.decode(bytes) === longRun + '�');
      const malformed = suffix.length === 1;
      check(decoder.decode(bytes, {stream:true}) === longRun + (malformed ? '�' : ''));
      check(decoder.decode(new Uint8Array([0x80])) === (malformed ? '�' : '☀'));
      let rejected = false;
      const fatal = new TextDecoder('utf8', {fatal:true});
      try { fatal.decode(bytes); } catch (e) { rejected = e instanceof TypeError; }
      check(rejected && fatal.decode(bytes.subarray(0, longRun.length)) === longRun);
      cases++;
    }
  }
  console.log('codec run boundaries', cases);
})();
