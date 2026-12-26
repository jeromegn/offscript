// A promoted function reads its cells, names and functions through addresses
// its unit's linker sets (src/unit_addresses.rs). Cells keep their distance
// to one base; a name may resolve to an equal one another unit already placed.
// A background module promotion uses the relocatable version.
const prefix = 'p';
let hits = 0;

function first(node) { return node.uniqueKind + ':' + node.uniqueProps.className; }
function escape(text) { hits++; return text === '' ? text : text + '.'; }

// Many read, write and method cells in one body, most in arms not taken.
function render(node, depth) {
  if (node == null) return '';
  if (typeof node === 'string') return escape(node);
  if (Array.isArray(node)) {
    let out = '';
    for (let i = 0; i < node.length; i++) out += render(node[i], depth + 1);
    return out;
  }
  const kind = node.uniqueKind, props = node.uniqueProps;
  let out = '<' + kind, children = null;
  for (let name in props) {
    const value = props[name];
    switch (name) {
      case 'children': children = value; continue;
      case 'key': case 'ref': continue;
      case 'className': if ('class' in props) continue; name = 'class'; break;
      case 'style': out += value.color + value.size.width; continue;
      default: if (name.length > 20) { node.tooLong = name.slice(1); continue; }
    }
    out += ' ' + name + '=' + escape(prefix + value);
  }
  node.seen = (node.seen | 0) + 1;
  return out + '>' + render(children, depth + 1);
}

// The same names as `render`, compiled in another unit after it.
function second(node) {
  let total = 0;
  for (const name in node.uniqueProps) total += name.length + node.uniqueKind.length + node.seen;
  return total;
}

function tree(n) {
  const leaf = n % 3 === 0 ? { uniqueKind: 'b', uniqueProps: { style: { color: 'red', size: { width: n } } } }
    : { uniqueKind: 'i', uniqueProps: { class: n, className: 'hidden', key: n } };
  return { uniqueKind: 'ul', uniqueProps: { className: 'c' + n, children: ['a', leaf, null, 't' + n] } };
}

let checksum = 0, last;
for (let round = 0; round < 400; round++) {
  last = tree(round % 7);
  const text = render(last, 0);
  for (let i = 0; i < text.length; i++) checksum = (checksum * 31 + text.charCodeAt(i)) | 0;
}
for (let round = 0; round < 400; round++) checksum = (checksum + second(last)) | 0;

// Cells must follow a shape change, an accessor and a deleted property.
const odd = tree(1);
Object.defineProperty(odd, 'uniqueKind', { get() { return 'got'; }, configurable: true });
odd.uniqueProps.aNameLongerThanTwentyUnits = 1;
console.log(render(odd, 0), odd.tooLong, odd.seen);
delete odd.uniqueKind;
console.log(render(odd, 0), odd.seen, first(tree(5)));
console.log(render(tree(1), 0));
console.log(render(tree(3), 0));
console.log(checksum, hits);
