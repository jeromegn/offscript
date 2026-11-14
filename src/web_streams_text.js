    // Encoding streams retain a scalar high surrogate, never a substring view
    // which could keep a large input backing allocation alive between writes.
    class TextEncoderStream {
      constructor() {
        const encoder = codec(0, undefined, undefined);
        const s = bind(this, {kind: 'encoderStream', encoder: encoder, pending: -1, stream: undefined});
        const transformer = {
          transform(chunk, controller) {
            let text = `${chunk}`;
            if (s.pending >= 0) { text = call1(fromCharCode, undefined, s.pending) + text; s.pending = -1; }
            if (text.length > 0) {
              const end = call1(charCodeAt, text, text.length - 1);
              if (end >= 55296 && end <= 56319) {
                s.pending = end;
                text = call2(stringSlice, text, 0, text.length - 1);
              }
            }
            if (text.length > 0) transformEnqueue(state(controller).stream, codec(2, encoder, text));
          },
          flush(controller) {
            if (s.pending >= 0) { s.pending = -1; transformEnqueue(state(controller).stream, codec(2, encoder, '\ufffd')); }
          }
        };
        setPrototype(transformer, null);
        s.stream = new TransformStream(transformer);
      }
      get encoding() { state(this, 'encoderStream'); return 'utf-8'; }
      get readable() { return state(state(this, 'encoderStream').stream).readable; }
      get writable() { return state(state(this, 'encoderStream').stream).writable; }
    }
    class TextDecoderStream {
      constructor(label = 'utf-8', options = undefined) {
        const text = `${label}`, o = dictionary(options);
        const fatal = !!member(o, 'fatal'), ignoreBOM = !!member(o, 'ignoreBOM');
        const flags = {fatal: fatal, ignoreBOM: ignoreBOM}; setPrototype(flags, null);
        const decoder = codec(1, text, flags);
        const s = bind(this, {kind: 'decoderStream', decoder: decoder, stream: undefined});
        const transformer = {
          transform(chunk, controller) {
            const output = codec(3, decoder, chunk);
            if (output.length > 0) transformEnqueue(state(controller).stream, output);
          },
          flush(controller) {
            const output = codec(4, decoder, undefined);
            if (output.length > 0) transformEnqueue(state(controller).stream, output);
          }
        };
        setPrototype(transformer, null);
        s.stream = new TransformStream(transformer);
      }
      get encoding() { return codec(5, state(this, 'decoderStream').decoder, undefined); }
      get fatal() { return codec(6, state(this, 'decoderStream').decoder, undefined); }
      get ignoreBOM() { return codec(7, state(this, 'decoderStream').decoder, undefined); }
      get readable() { return state(state(this, 'decoderStream').stream).readable; }
      get writable() { return state(state(this, 'decoderStream').stream).writable; }
    }
    const extraConstructors = {TextEncoderStream, TextDecoderStream};
