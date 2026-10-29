function check(value, label) { if (!value) throw new Error(label); }
// IsArray looks through proxies and treats Array.prototype as an array.
check(Object.prototype.toString.call(new Proxy([], {})) === '[object Array]', 'array proxy');
check(Object.prototype.toString.call(Array.prototype) === '[object Array]', 'Array.prototype');
check(Object.prototype.toString.call(new Proxy({}, {})) === '[object Object]', 'plain proxy');
var revocable = Proxy.revocable([], {});
revocable.revoke();
var threw = false;
try { Object.prototype.toString.call(revocable.proxy); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'revoked array proxy throws TypeError');
