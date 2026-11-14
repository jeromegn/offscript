var fragments = ['U', 'RL', 'Readable', 'Stream', 'fet', 'ch', 'structured', 'Clone'];
var root = globalThis;
console.log(typeof root[fragments[0] + fragments[1]], typeof root[fragments[2] + fragments[3]], typeof root[fragments[4] + fragments[5]], typeof root[fragments[6] + fragments[7]]);
console.log(Object.getOwnPropertyNames(root).includes('fetch'));
