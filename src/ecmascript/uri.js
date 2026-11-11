// URI encoding and decoding builtins. Keep mutable guest intrinsics captured;
// the natives work directly in UTF-16 so malformed surrogate/UTF-8 input is
// rejected.
(function () {
  var globalObject = globalThis;
  var defineProperty = Object.defineProperty;
  var toString = JAWSM.ToString;
  // Encode and Decode run natively (fs_uri_encode, fs_uri_decode in
  // vendor/jawsm/src/wasm.rs) on the converted string.
  var uriEncode = __es.uri_encode;
  var uriDecode = __es.uri_decode;
  function encode(value, component) {
    return uriEncode(toString(value), component ? 1 : 0);
  }

  function decode(value, component) {
    return uriDecode(toString(value), component ? 1 : 0);
  }

  var encodeURIIntrinsic = ({ encodeURI(uri) { return encode(uri, false); } }).encodeURI;
  var encodeURIComponentIntrinsic = ({ encodeURIComponent(uriComponent) { return encode(uriComponent, true); } }).encodeURIComponent;
  var decodeURIIntrinsic = ({ decodeURI(uri) { return decode(uri, false); } }).decodeURI;
  var decodeURIComponentIntrinsic = ({ decodeURIComponent(encodedURI) { return decode(encodedURI, true); } }).decodeURIComponent;

  defineProperty(globalObject, 'encodeURI', {
    value: encodeURIIntrinsic, writable: true, enumerable: false, configurable: true
  });
  defineProperty(globalObject, 'encodeURIComponent', {
    value: encodeURIComponentIntrinsic, writable: true, enumerable: false, configurable: true
  });
  defineProperty(globalObject, 'decodeURI', {
    value: decodeURIIntrinsic, writable: true, enumerable: false, configurable: true
  });
  defineProperty(globalObject, 'decodeURIComponent', {
    value: decodeURIComponentIntrinsic, writable: true, enumerable: false, configurable: true
  });
}());
