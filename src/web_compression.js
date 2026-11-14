// Compression Standard wrappers. Original algorithms; compiled ahead of time.
(function () {
  'use strict';
  const op = __es.compression, stateOp = __es.streams_state;
  const create = Object.create, call1 = __es.call1;
  const TypeErrorCtor = TypeError;
  function initialize() {
    const Transform = op(5, undefined, undefined), enqueue = op(6, undefined, undefined);
    function state(value, kind) {
      const s = stateOp(value, undefined);
      if (s === undefined || s.kind !== kind) throw new TypeErrorCtor('Incompatible compression receiver');
      return s;
    }
    function setup(self, format, mode, kind) {
      // The native constructor has already converted and validated the enum.
      const handle = op(0, format, mode);
      const transformer = create(null);
      transformer.transform = function (chunk, controller) {
        try {
          const batch = op(1, handle, chunk);
          if (batch !== undefined) for (let i = 0; i < batch.length; i++) call1(enqueue, controller, batch[i]);
          op(2, handle, undefined);
        } catch (e) { op(4, handle, undefined); throw e; }
      };
      transformer.flush = function (controller) {
        try {
          const batch = op(3, handle, undefined);
          if (batch !== undefined) for (let i = 0; i < batch.length; i++) call1(enqueue, controller, batch[i]);
          op(2, handle, undefined);
        } finally { op(4, handle, undefined); }
      };
      transformer.cancel = function () { op(4, handle, undefined); };
      const stream = new Transform(transformer);
      // Only the two streams, not the public wrapper, own the host context.
      stateOp(self, {kind: kind, stream: stream});
    }
    function compression(format) { setup(this, format, 0, 'compressionStream'); }
    function decompression(format) { setup(this, format, 1, 'decompressionStream'); }
    function cr() { return stateOp(state(this, 'compressionStream').stream, undefined).readable; }
    function cw() { return stateOp(state(this, 'compressionStream').stream, undefined).writable; }
    function dr() { return stateOp(state(this, 'decompressionStream').stream, undefined).readable; }
    function dw() { return stateOp(state(this, 'decompressionStream').stream, undefined).writable; }
    return [compression, decompression, cr, cw, dr, dw];
  }
  __es.compression_register(initialize);
})();
