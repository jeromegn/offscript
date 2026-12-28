// Regression for Wave 4 Node super-bundle lexical path resolution & root clamping.
function bundleResolve(referrer, specifier) {
  if (specifier.slice(0, 2) !== './' && specifier.slice(0, 3) !== '../') return undefined;
  var parts = referrer.split('/');
  parts.pop();
  var root = parts.length > 0 && parts[0] === '' ? 1 : 0;
  var segments = specifier.split('/');
  for (var i = 0; i < segments.length; i++) {
    var segment = segments[i];
    if (segment === '.' || segment === '') continue;
    if (segment === '..') {
      if (parts.length > root && parts[parts.length - 1] !== '..') parts.pop();
      else if (root === 0) parts.push(segment);
    } else parts.push(segment);
  }
  return parts.join('/');
}

print(bundleResolve('/app/.output/server/chunks/routes/renderer.mjs', '../virtual/entry.mjs'));
print(bundleResolve('/app/server.mjs', '../../etc/passwd'));
print(bundleResolve('/a/b/c.mjs', './d/./e/../f.mjs'));
print(bundleResolve('chunks/a.mjs', '../b.mjs'));
print(bundleResolve('a.mjs', '../outside.mjs'));
print(bundleResolve('/app/server.mjs', 'node:http'));
