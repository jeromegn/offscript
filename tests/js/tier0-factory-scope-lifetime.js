var allocationSize = 1;
function lifetimeFactory(n, size) {
    {
        let dead = new Uint8Array(size);
        dead[0] = n;
        return function () { try { return n; } finally {} };
    }
}
var retainedClosures = [];
for (var i = 0; i < 16; i++) retainedClosures.push(lifetimeFactory(i, allocationSize));
function throwingLifetimeFactory(n, size) {
    {
        const dead = new Uint8Array(size);
        dead[0] = n;
        retainedClosures.push(function () { try { return n; } finally {} });
        throw n;
    }
}
for (var i = 0; i < 16; i++) {
    try { throwingLifetimeFactory(i, allocationSize); } catch (e) { if (e !== i) throw e; }
}
var result = 0;
for (var i = 0; i < retainedClosures.length; i++) result += retainedClosures[i]();
print(result);

function mappedLifetimeFactory(n) {
    var alias = arguments;
    return function (v) { try { alias[0] = v; return n; } finally {} };
}
var mappedLifetime = mappedLifetimeFactory(1);
print(mappedLifetime(7)); print(mappedLifetime(9));
function capturedArgumentsFactory(n) { return () => arguments[0]; }
print(capturedArgumentsFactory(13)());
