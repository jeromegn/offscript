// Everything below lives in the global scope on purpose: inline page scripts
// and Octane-style files keep their state in global `var`s.
var gsum = 0, gcount = 0, garr = [], gobj = { a: 1, b: 2, c: 3 };
function gstep(i) { gcount++; return i % 7; }
var __bench = {
  setup: function () { for (var i = 0; i < 1000; i++) garr.push(i); },
  run: function () {
    gsum = 0;
    for (var k = 0; k < 20; k++) {
      for (var i = 0; i < 1000; i++) {
        gsum += gstep(i) + garr[i] + gobj.a;
        gobj.b = gsum & 0xffff;
      }
    }
    return gsum;
  },
  check: function () { return 'gsum=' + gsum + ' gcount=' + gcount + ' b=' + gobj.b; }
};
