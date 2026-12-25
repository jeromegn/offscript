// Web, codec and WebCrypto natives take the plain call path when their bodies
// cannot observe the call protocol (src/call_protocol.rs). Their receivers,
// new.target, callbacks, accessors and call depth must stay as specified.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function throws(f, type, label) {
  try { f(); } catch (e) { check(e instanceof type, true, label); return; }
  throw new Error(label + ': nothing thrown');
}
var global = this;
function getter(prototype, name) { return Object.getOwnPropertyDescriptor(prototype, name).get; }

// A native sees the receiver it was given, never a converted one, from
// sloppy and strict callers, directly, by an alias and through Reflect.
var href = getter(URL.prototype, 'href'), get = Headers.prototype.get, has = URLSearchParams.prototype.has;
function sloppyReceivers() {
  throws(function () { href.call(undefined); }, TypeError, 'sloppy href');
  throws(function () { get('a'); }, TypeError, 'sloppy get');
  throws(function () { has.call(1, 'a'); }, TypeError, 'sloppy has');
  check(href.call(new URL('http://a/b')), 'http://a/b', 'sloppy alias');
  implicitSloppy = 1;
  return this === global;
}
function strictReceivers() {
  'use strict';
  throws(function () { href.call(undefined); }, TypeError, 'strict href');
  throws(function () { get('a'); }, TypeError, 'strict get');
  throws(function () { Reflect.apply(has, 'text', ['a']); }, TypeError, 'strict has');
  check(Reflect.apply(href, new URL('http://a/b'), []), 'http://a/b', 'strict alias');
  throws(function () { implicitStrict = 1; }, ReferenceError, 'strict assignment');
  return this === undefined;
}
for (var i = 0; i < 20; i++) {
  check(sloppyReceivers(), true, 'sloppy caller');
  check(strictReceivers(), true, 'strict caller');
}

// new.target: a plain call fails, a subclass and Reflect.construct set the prototype.
throws(function () { URL('http://a/'); }, TypeError, 'URL without new');
throws(function () { new get('a'); }, TypeError, 'new on a method');
class SubURL extends URL { get label() { return 'sub ' + super.pathname; } }
check(new SubURL('http://a/p').label, 'sub /p', 'subclass and super');
function Target() {}
check(Object.getPrototypeOf(Reflect.construct(URLSearchParams, ['a=1'], Target)), Target.prototype, 'new.target');
check(Object.getPrototypeOf(Reflect.construct(Event, ['x'], Target)), Target.prototype, 'Event new.target');

// Callbacks of a native have their own arguments, callee, receiver and home object.
var params = new URLSearchParams('a=1&b=2'), seen = [];
params.forEach(function callback(value, key, owner) {
  seen.push(arguments.length, arguments.callee === callback, this === global, new.target === undefined, owner === params);
});
check(seen.join(), '3,true,true,true,true,3,true,true,true,true', 'sloppy callback');
seen = [];
var base = { tag: function () { return 'base'; } };
var derived = {
  __proto__: base,
  visit() { 'use strict'; seen.push(super.tag(), this); },
  toString() { return 'x-' + super.tag(); }
};
new Headers([['a', '1']]).forEach(derived.visit, 7);
check(seen.join(), 'base,7', 'strict method callback');
check(new Headers([['x-base', 'found']]).get(derived), 'found', 'coercion through super');
check(params.has({ toString: function () { return typeof this === 'object' && arguments.length === 0 ? 'a' : 'no'; } }), true, 'coercion receiver');

// Natives as accessors and behind proxies.
var holder = Object.create(new URL('http://host/'), { own: { get: href } });
throws(function () { holder.own; }, TypeError, 'accessor receiver');
throws(function () { holder.href; }, TypeError, 'inherited accessor receiver');
throws(function () { new Proxy(new URL('http://a/'), {}).href; }, TypeError, 'proxy receiver');
var trapped = new Proxy(has, { apply: function (target, receiver, list) { return target.apply(receiver, list) + '!'; } });
check(trapped.call(params, 'a'), 'true!', 'proxied native');
check(has.bind(params, 'b')(), true, 'bound native');

// Listeners, their receivers and strictness.
var target = new EventTarget(), heard = [];
target.addEventListener('x', function (event) { heard.push(this === target, arguments.length, event.type); });
target.addEventListener('x', { handleEvent: function () { heard.push(typeof this.handleEvent); } });
target.addEventListener('x', function () { 'use strict'; try { undeclaredInListener = 1; } catch (e) { heard.push(e.name); } });
target.dispatchEvent(new Event('x'));
check(heard.join(), 'true,1,x,function,ReferenceError', 'listeners');

// Recursion through natives reaches the depth limit, which recovers, also
// after many exceptions have left natives.
for (var j = 0; j < 20000; j++) { try { href.call(null); } catch (e) { if (!(e instanceof TypeError)) throw e; } }
function throughForEach() { params.forEach(throughForEach); }
function throughCoercion() { return params.has({ toString: throughCoercion }); }
for (var k = 0; k < 3; k++) {
  throws(throughForEach, RangeError, 'recursion through forEach');
  throws(throughCoercion, RangeError, 'recursion through coercion');
}
check(sloppyReceivers(), true, 'after the depth limit');

check(new TextDecoder().decode(new TextEncoder().encode('h\u00e9')), 'h\u00e9', 'codec');
throws(function () { TextEncoder.prototype.encode.call({}, 'a'); }, TypeError, 'codec receiver');

// WebCrypto's own copies of the runtime's natives.
(async function () {
  'use strict';
  var name = { toString() { return 'SHA-256'; } };
  var digest = new Uint8Array(await crypto.subtle.digest({ name: name }, new Uint8Array([1, 2, 3])));
  check(digest.length + ':' + digest[0], '32:3', 'digest');
  check(this, undefined, 'after await');
  console.log('done');
})().catch(function (e) { console.log(String(e)); });
