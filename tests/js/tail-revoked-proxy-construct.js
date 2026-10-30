function check(value, label) { if (!value) throw new Error(label); }
// Reading newTarget.prototype can revoke a proxy newTarget. The base
// constructor then throws a TypeError before its body runs.
var ran = false;
var handlers = { get: function(target, key) { if (key === 'prototype') { handle.revoke(); } return undefined; } };
var handle = Proxy.revocable(function() { ran = true; }, handlers);
var threw = false;
try { new handle.proxy(); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'revoked newTarget throws TypeError');
check(!ran, 'body does not run');
// A revoked proxy that is not read cannot be constructed either.
var second = Proxy.revocable(function() {}, {});
second.revoke();
threw = false;
try { new second.proxy(); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'revoked proxy constructor throws TypeError');
