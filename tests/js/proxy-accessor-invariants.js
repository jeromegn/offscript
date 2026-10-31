// Proxy [[DefineOwnProperty]] invariants for non-configurable accessors, and
// IsCompatiblePropertyDescriptor for accessors.
var getter = function () { return 1; }, other = function () { return 2; };
var target = {}; Object.defineProperty(target, 'a', { get: getter, configurable: false });
var p = new Proxy(target, { defineProperty: function () { return true; } });
try { Object.defineProperty(p, 'a', { get: getter }); console.log('same getter ok'); } catch (e) { console.log('same getter', e.constructor.name); }
try { Object.defineProperty(p, 'a', { get: other }); console.log('other getter ok'); } catch (e) { console.log('other getter', e.constructor.name); }
var t2 = {}; Object.defineProperty(t2, 'b', { get: getter, set: undefined, configurable: false, enumerable: true });
var p2 = new Proxy(t2, { getOwnPropertyDescriptor: function () { return { get: getter, set: undefined, configurable: false, enumerable: true }; } });
try { console.log(JSON.stringify(Object.keys(Object.getOwnPropertyDescriptor(p2, 'b')))); } catch (e) { console.log('gopd same', e.constructor.name); }
var p3 = new Proxy(t2, { getOwnPropertyDescriptor: function () { return { get: other, set: undefined, configurable: false, enumerable: true }; } });
try { Object.getOwnPropertyDescriptor(p3, 'b'); console.log('gopd other ok'); } catch (e) { console.log('gopd other', e.constructor.name); }
var s = 'ab'; for (var i = 0; i < 12; i++) s = s + s; var r = s + 'x'; console.log(r.length, r.charAt(100), r.indexOf('x'));
