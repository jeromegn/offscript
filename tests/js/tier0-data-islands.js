// Guarded setup operations must preserve order, values and site identity.
var savedTemplate;
function templateTag(parts) {
  if (savedTemplate && savedTemplate !== parts) throw new Error('template identity');
  savedTemplate = parts;
  return parts.raw[0] + ':' + Object.isFrozen(parts) + ':' + Object.isFrozen(parts.raw);
}
function Tuple(a, b, c, d, e, f, g, h) { this.count = arguments.length; this.value = h; }
function islandFactory(value) {
  let prefix = 'first second third'.split(' ').slice(-2).join('/'),
      Container = class extends Tuple { sum() { return this.count; } },
      payload = new Container(0, 1, 2, 3, 4, 5, 6, value);
  let object = { method() { return value; }, prefix, flag: value === 7 ? 'yes' : '' };
  return [object.method(), object.prefix, object.flag, payload.sum(), templateTag`raw\ntext`].join('|');
}
print(islandFactory(7));
print(islandFactory(7));
print(islandFactory(7));
function throwingIsland() {
  let before = 1, Bad = class extends null {};
  return new Bad();
}
for (let attempt = 0; attempt < 3; attempt++) {
  try { throwingIsland(); } catch (error) { print(error instanceof TypeError); }
}
print('tier0 data islands ok');
