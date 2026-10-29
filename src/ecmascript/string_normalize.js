// String.prototype.normalize. The receiver and form are converted and the form
// is validated as the specification orders them. Normalization of ASCII text is
// the identity. Non-ASCII text needs Unicode decomposition and composition data,
// which this runtime does not carry, so it throws instead of returning text that
// may be wrongly normalized.
(function () {
  var defineProperty = Object.defineProperty;
  var toString = __es.to_string;
  var callFunction = Function.prototype.call.bind(Function.prototype.call);
  var charCodeAt = String.prototype.charCodeAt;
  // The form is read from arguments: the specified length is 0.
  var normalize = ({ normalize() {
    'use strict';
    var form = arguments[0];
    if (this === null || this === undefined) throw new TypeError('String.prototype.normalize called on null or undefined');
    var string = toString(this);
    var formName = form === undefined ? 'NFC' : toString(form);
    if (formName !== 'NFC' && formName !== 'NFD' && formName !== 'NFKC' && formName !== 'NFKD') {
      throw new RangeError('String.prototype.normalize: invalid normalization form');
    }
    for (var index = 0; index < string.length; index++) {
      if (callFunction(charCodeAt, string, index) > 127) {
        throw new TypeError('String.prototype.normalize: non-ASCII text needs Unicode normalization data, which is not available');
      }
    }
    return string;
  }}).normalize;
  defineProperty(String.prototype, 'normalize', {
    value: normalize, writable: true, enumerable: false, configurable: true
  });
}());
