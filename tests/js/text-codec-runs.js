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
  console.log('codec run boundaries', cases);
})();
