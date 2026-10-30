// uglify-js's lib/minify.js assigns `atob` and `btoa` at load time when there
// is no Buffer (they are only used for inline source maps). Ferroscript has
// neither; define them where missing so every engine runs the same code.
(function () {
  var chars = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  if (typeof btoa === 'undefined') {
    __bench_global.btoa = function (input) {
      var s = String(input), out = '';
      for (var i = 0; i < s.length; i += 3) {
        var a = s.charCodeAt(i), b = s.charCodeAt(i + 1), c = s.charCodeAt(i + 2);
        if (a > 255 || b > 255 || c > 255) throw new Error('btoa: character out of range');
        var n = (a << 16) | ((b || 0) << 8) | (c || 0);
        out += chars.charAt(n >> 18 & 63) + chars.charAt(n >> 12 & 63) +
          (i + 1 < s.length ? chars.charAt(n >> 6 & 63) : '=') + (i + 2 < s.length ? chars.charAt(n & 63) : '=');
      }
      return out;
    };
  }
  if (typeof atob === 'undefined') {
    __bench_global.atob = function (input) {
      var s = String(input).replace(/=+$/, ''), out = '', bits = 0, acc = 0;
      for (var i = 0; i < s.length; i++) {
        var v = chars.indexOf(s.charAt(i));
        if (v < 0) throw new Error('atob: invalid character');
        acc = (acc << 6) | v; bits += 6;
        if (bits >= 8) { bits -= 8; out += String.fromCharCode((acc >> bits) & 255); }
      }
      return out;
    };
  }
})();
