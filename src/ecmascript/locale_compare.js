// String.prototype.localeCompare without locale data: strings compare by UTF-16
// code units, and the result is -1, 0 or 1. Canonically equivalent strings are
// not treated as equal.
(function () {
  var defineProperty = Object.defineProperty;
  var toString = __es.to_string;
  var localeCompare = ({ localeCompare(that) {
    'use strict';
    if (this === null || this === undefined) throw new TypeError('String.prototype.localeCompare called on null or undefined');
    var left = toString(this);
    var right = toString(that);
    if (left === right) return 0;
    return left < right ? -1 : 1;
  }}).localeCompare;
  defineProperty(String.prototype, 'localeCompare', {
    value: localeCompare, writable: true, enumerable: false, configurable: true
  });
}());
