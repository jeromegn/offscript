(function () {
  function assert(ok, label) { if (!ok) throw new Error(label); }
  function reflectName(value) { return value + 'é🦀'; }
  var source = reflectName.toString();
  assert(source.indexOf('reflectName') >= 0 && source.indexOf('é🦀') >= 0, 'Unicode reflection');
  assert(reflectName('x') === 'xé🦀', 'function result');
  assert(reflectName.name === 'reflectName' && reflectName.length === 1, 'metadata');
  var alias = reflectName;
  reflectName.extra = 7;
  assert(alias.extra === 7, 'identity');
  function stackFrame() { return new Error('trace').stack; }
  assert(typeof stackFrame() === 'string', 'stack source');
  console.log('pending source reflection oracle passed');
})();
