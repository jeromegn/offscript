// The first iteration installs each selected body; later iterations create
// distinct closures after installation. Run lazily with both one-body and
// whole-fixture batches, as well as eagerly and without function tables.
function installedCheck(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
var installedPrevious, installedSource, installedUnused = 0;
var installedMarker = {}, installedSaved = [];
var installedDepthCount = 0, installedDepthLimit;
for (let round = 0; round < 4; round++) {
  let captured = round * 10;
  var installedBundle = {
    plain: function installedPlain(value) { 'use strict'; return captured + value; },
    sloppy: function () { return [this === globalThis, typeof this, Number(this), captured].join(':'); },
    strict: function () { 'use strict'; return this; },
    mapped: function (value) { arguments[0] += captured; return value; },
    ctor: function InstalledCtor(value) { this.value = value + captured; this.target = new.target; this.self = InstalledCtor; },
    recursive: function installedRecursive(n) { return n ? 1 + installedRecursive(n - 1) : captured; },
    overflow: function installedOverflow() { return 1 + installedOverflow(); },
    throwing: function () { throw installedMarker; },
    unused: function () { installedUnused++; throw new Error('unused body executed'); }
  };
  installedCheck(installedBundle.plain.name, 'installedPlain', 'name before first call');
  installedCheck(installedBundle.plain.length, 1, 'length before first call');
  var source = Function.prototype.toString.call(installedBundle.plain);
  if (round) {
    installedCheck(source, installedSource, 'same body source');
    installedCheck(installedBundle.plain === installedPrevious, false, 'fresh Function identity');
    installedCheck(installedBundle.plain.prototype === installedPrevious.prototype, false, 'fresh prototype');
  } else installedSource = source;
  installedPrevious = installedBundle.plain;
  installedSaved.push(installedBundle.plain);
  Object.defineProperty(installedBundle.plain, 'name', { value: 'round' + round });
  installedBundle.plain.prototype.round = round;
  installedCheck(installedBundle.plain(3), captured + 3, 'plain captured binding');
  installedCheck(installedBundle.plain.name, 'round' + round, 'mutated reflection');
  installedCheck(installedBundle.sloppy.call(7), 'false:object:7:' + captured, 'sloppy boxed receiver');
  installedCheck(installedBundle.sloppy.call(null).split(':')[0], 'true', 'sloppy global receiver');
  installedCheck(installedBundle.strict.call(undefined), undefined, 'strict undefined receiver');
  installedCheck(installedBundle.strict.call(7), 7, 'strict primitive receiver');
  installedCheck(installedBundle.mapped(2), captured + 2, 'mapped argument');
  var constructor = installedBundle.ctor;
  var instance = new constructor(4);
  installedCheck(instance.value, captured + 4, 'constructor scope');
  installedCheck(instance.target === constructor && instance.self === constructor, true, 'new.target and current function');
  installedCheck(Object.getPrototypeOf(instance), constructor.prototype, 'constructor prototype');
  installedCheck(installedBundle.recursive(12), captured + 12, 'named recursion');
  for (var attempt = 0; attempt < 2; attempt++) {
    var overflowed = false;
    try { installedBundle.overflow(); } catch (error) { overflowed = error instanceof RangeError; }
    installedCheck(overflowed, true, 'call-depth guard');
    installedCheck(installedBundle.recursive(2), captured + 2, 'budget restored');
  }
  // Recursion through an outer binding does not observe current_function,
  // so optimized bodies can be PLAIN. First-stub compensation and installed
  // creation must reach the same budget boundary, once per logical call.
  var installedPlainDepth = function () { installedDepthCount++; return 1 + installedPlainDepth(); };
  installedDepthCount = 0;
  var plainOverflowed = false;
  try { installedPlainDepth(); } catch (error) { plainOverflowed = error instanceof RangeError; }
  installedCheck(plainOverflowed, true, 'plain call-depth guard');
  if (round === 0) installedDepthLimit = installedDepthCount;
  else installedCheck(installedDepthCount, installedDepthLimit, 'equal cold and installed plain call budget');
  try { installedBundle.throwing(); throw new Error('throw missing'); }
  catch (error) { installedCheck(error, installedMarker, 'throw identity'); }
  installedCheck(installedBundle.strict.call(installedMarker), installedMarker, 'protocol restored after throw');
  installedCheck(installedBundle.plain.bind(null, 5)(), captured + 5, 'bound target');
  installedCheck(new Proxy(installedBundle.plain, {})(6), captured + 6, 'proxy target');
  var home = { __proto__: { value: captured }, method() { return super.value + 1; } };
  installedCheck(home.method(), captured + 1, 'home object fallback');
  captured++;
  installedCheck(installedBundle.plain(0), round * 10 + 1, 'shared mutable capture');
}
installedCheck(installedSaved.map(function (fn) { return fn(0); }).join(), '1,11,21,31', 'retained scopes');
installedCheck(installedUnused, 0, 'creation has no body side effects');
print('installed lazy closures ok');
