// Capture the engine's bulk substring operation before the shared wrapper.
var __quickStringSlice = String.prototype.slice;
var __native = {
  string_slice: function (text, start, end) { return __quickStringSlice.call(text, start, end); },
  parse_decimal: function (text) { return +text; },
  bytes_new: function (n) { return new Uint8Array(n); },
  bytes_get: function (b, i) { return b[i]; },
  bytes_set: function (b, i, v) { b[i] = v; },
  bytes_copy: function (d, di, s, si, n) { d.set(s.subarray(si, si + n), di); },
  u32: function (b, i) { return new DataView(b.buffer, b.byteOffset, b.byteLength).getUint32(i, true); },
  await_jobs: function () {},
  promise_prototype: function () {},
  emit: function (kind, id, aux, meta, mo, ml, body, bo, bl) {
    __emitPacket(kind, id, aux, __fsDecoder.decode(__fsView(meta, mo, ml)), body.slice(bo, bo + bl).buffer);
  }
};
var __es = __native;
function __quickEvent(buffer) { __fsEvent(new Uint8Array(buffer)); }
// Native async functions use QuickJS's intrinsic promises, even though the
// shared HTTP library supplies its own Promise constructor. Preserve request
// context on those native continuations too; WeakMap does not retain promises.
var __quickOwners = new WeakMap(), __quickOwnerStack = [];
function __quickPromiseHook(kind, promise) {
  if (kind === 0) __quickOwners.set(promise, __fsOwner || 0);
  else if (kind === 1) { __quickOwnerStack.push(__fsOwner); __fsOwner = __quickOwners.get(promise) || 0; }
  else if (kind === 2) __fsOwner = __quickOwnerStack.pop();
}
