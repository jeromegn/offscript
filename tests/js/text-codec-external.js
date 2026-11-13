// Also run by the external-memory fixture with its genuine externalBuffer.
(function () {
  function check(value) { if (!value) throw new Error('external codec mismatch'); }
  const buffer=typeof externalBuffer==='undefined'?new ArrayBuffer(65536):externalBuffer;
  const encoder=new TextEncoder(),decoder=new TextDecoder();
  for(const text of ['ASCII bytes',(String.fromCharCode(233)+'ASCII bytes').slice(1),'éÿ','Aé中😀\ud800Z']) {
    const expected=encoder.encode(text);
    for(let size=0;size<=expected.length+1;size++) {
      const view=new Uint8Array(buffer,1024,size);view.fill(77);
      const ordinary=new Uint8Array(size);ordinary.fill(77);
      const actual=encoder.encodeInto(text,view),reference=encoder.encodeInto(text,ordinary);
      check(JSON.stringify(actual)===JSON.stringify(reference));
      check(Array.from(view).join(',')===Array.from(ordinary).join(','));
      check(decoder.decode(view)===decoder.decode(ordinary));
      check(decoder.decode(new DataView(buffer,1024,size))===decoder.decode(ordinary));
    }
  }
  console.log('external codecs ok');
})();
