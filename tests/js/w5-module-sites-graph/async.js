// Async blocks whose only name-keyed operations are module variables: their
// reads are cached like those of other blocks, and stay live.
export const lines = [];
function log(text) { lines.push(text); }
let current = first;
let count = 0;
let missing;
function first(x) { return 'first ' + x; }
function second(x) { return 'second ' + x; }
function swap() { current = current === first ? second : first; }
function bump() { count++; return count; }

async function leaf(x) { return x + 1; }
async function inner(x) { const y = await leaf(x); return y + 1; }
async function outer(x) { const y = await inner(x); return y + 1; }
async function live(n) {
  for (let i = 0; i < n; i++) {
    log(current(i));
    swap();
    await i;
    bump();
  }
  return count;
}
async function shadow(leaf) { return await leaf(1); }
async function early() { return late; }
async function assign() { missing = await leaf(4); return missing; }
async function kind() { await 0; return typeof absent + ' ' + typeof leaf; }
async function unbound() { await 0; return absent; }
function name(error) { return error.name; }
async function caught(f) { try { return await f(); } catch (error) { return name(error); } }
async function order(tag, f) { log(tag + ' start'); await f(1); log(tag + ' end'); }

log(await caught(early));
const late = 'late';
log(await caught(early));
for (let i = 0; i < 4; i++) log('chain ' + await outer(i));
log('live ' + await live(4));
log('shadow ' + await shadow(async x => x * 10));
log('assign ' + await assign() + ' ' + missing);
log(await kind());
log(await caught(unbound));
log(await caught(unbound));
const thenable = () => ({ then(resolve) { log('then'); resolve(7); } });
await Promise.all([order('a', leaf), order('b', thenable), order('c', x => x)]);
const { constructor } = Promise.prototype;
Object.defineProperty(Promise.prototype, 'constructor', {
  configurable: true, get() { log('constructor'); return constructor; } });
log('patched ' + await leaf(1));
Object.defineProperty(Promise.prototype, 'constructor', { configurable: true, writable: true, value: constructor });
log('restored ' + await outer(1));
console.log(lines.join('\n'));
