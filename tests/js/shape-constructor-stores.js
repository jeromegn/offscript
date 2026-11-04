const out = console.log;
function P(v) { this.x = v; this.y = v + 1; this.z = v + 2; }
P.prototype = {x: 0, y: 0, z: 0};
let total = 0;
for (let i = 0; i < 40; i++) { const o = new P(i); total += o.x + o.y + o.z; }
out(total, Object.keys(new P(4)).join(','));
const uninitialized = Object.create(P.prototype);
out(uninitialized.x, uninitialized.y, uninitialized.z);
Object.freeze(P.prototype);
const frozen = new P(10);
out(frozen.x, frozen.y, frozen.z, Object.keys(frozen).join(','));
function Strict(v) { 'use strict'; this.x = v; }
Strict.prototype = P.prototype;
try { new Strict(1); } catch (e) { out(e.name); }
let calls = 0;
const setterProto = Object.create(P.prototype);
Object.defineProperty(setterProto, 'other', {set(v) { calls += v; }, configurable: true});
function Setter(v) { this.other = v; this.y = v; }
Setter.prototype = setterProto;
const s = new Setter(7);
out(calls, Object.hasOwn(s, 'other'), s.y);
function Wide(v) {
  this.a = v; this.b = v; this.c = v; this.d = v;
  this.e = v; this.f = v; this.g = v; this.h = v;
}
let count = 0;
for (let i = 0; i < 40; i++) count += Object.keys(new Wide(i)).length;
out(count);
const readonly = {x: 1}; Object.defineProperty(readonly, 'x', {writable: false});
const target = Object.create(readonly);
out(Reflect.set(target, 'x', 2), target.x, Object.hasOwn(target, 'x'));
const allowed = Object.create({x: 1}); allowed.x = 3;
out(allowed.x, Object.hasOwn(allowed, 'x'));
