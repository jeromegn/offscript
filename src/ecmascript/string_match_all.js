// String.prototype.matchAll. An argument with a @@matchAll method is dispatched
// to it. Otherwise a global RegExp is created by the RegExp constructor, as
// RegExpCreate does, and its @@matchAll method runs on the string.
(function () {
  var defineProperty = Object.defineProperty;
  var toString = __es.to_string;
  var callFunction = Function.prototype.call.bind(Function.prototype.call);
  var symbolMatch = Symbol.match, symbolMatchAll = Symbol.matchAll;
  var RegExpConstructor = typeof RegExp === 'function' ? RegExp : null;
  var matchAll = ({ matchAll(regexp) {
    'use strict';
    if (this === null || this === undefined) throw new TypeError('String.prototype.matchAll called on null or undefined');
    if (regexp !== undefined && regexp !== null) {
      // IsRegExp: @@match decides when present; objects without a RegExp
      // brand are not regular expressions.
      var isRegExp = false;
      if (typeof regexp === 'object' || typeof regexp === 'function') {
        var matchMethod = regexp[symbolMatch];
        if (matchMethod !== undefined) isRegExp = !!matchMethod;
      }
      if (isRegExp) {
        var flags = regexp.flags;
        if (flags === null || flags === undefined) throw new TypeError('String.prototype.matchAll: flags is null or undefined');
        if (toString(flags).indexOf('g') < 0) throw new TypeError('String.prototype.matchAll called with a non-global RegExp');
      }
      var matcher = regexp[symbolMatchAll];
      if (matcher !== undefined && matcher !== null) {
        if (typeof matcher !== 'function') throw new TypeError('String.prototype.matchAll: @@matchAll is not callable');
        return callFunction(matcher, regexp, this);
      }
    }
    var string = toString(this);
    if (RegExpConstructor === null) throw new TypeError('String.prototype.matchAll: RegExp is not available');
    var rx = new RegExpConstructor(regexp, 'g');
    return rx[symbolMatchAll](string);
  }}).matchAll;
  defineProperty(String.prototype, 'matchAll', {
    value: matchAll, writable: true, enumerable: false, configurable: true
  });
}());
