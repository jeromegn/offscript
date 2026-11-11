// ES2023 Array.prototype.with shim. Keep implementation state out of
// guest globals and capture every mutable intrinsic used after installation.
(function () {
  var toObject = JAWSM.ToObject;
  var lengthOfArrayLike = JAWSM.LengthOfArrayLike;
  var IntrinsicArray = Array;
  var arrayPrototype = IntrinsicArray.prototype;
  var defineProperty = Object.defineProperty;
  var defineArrayDataProperty = __es.define_array_data_property;
  var floor = Math.floor;
  var RangeErrorIntrinsic = RangeError;
  var TypeErrorIntrinsic = TypeError;

  // Keep this method in its own one-property literal. This compiler pattern
  // preserves method nonconstructibility through lowering.
  var withMethod = ({withImpl(index, value) {
    'use strict';
    if (this === null || this === undefined) throw new TypeErrorIntrinsic('Array.prototype.with called on null or undefined');
    var source = toObject(this);
    var length = +lengthOfArrayLike(source);
    var relative = +index;
    if (relative !== relative) relative = 0;
    else if (relative !== 0 && relative !== 1 / 0 && relative !== -1 / 0) relative = relative < 0 ? -floor(-relative) : floor(relative);
    var actual = relative < 0 ? length + relative : relative;
    if (actual < 0 || actual >= length) throw new RangeErrorIntrinsic('Invalid index');
    var result = new IntrinsicArray(length);
    for (var cursor = 0; cursor < length; cursor++) {
      defineArrayDataProperty(result, cursor, cursor === actual ? value : source[cursor]);
    }
    return result;
  }}).withImpl;
  defineProperty(withMethod, 'name', {value: 'with', configurable: true});
  // Array_with (vendor/jawsm/src/wasm.rs) copies an Array without holes
  // directly and calls withMethod for everything else.
  defineProperty(arrayPrototype, 'with', {value: JAWSM.ArrayNativeMethod(22, withMethod), writable: true, configurable: true});
}());
