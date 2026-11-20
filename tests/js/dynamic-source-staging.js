if (typeof globalThis.eval === 'function') {
  const src = 'function shortStagingName() { return 41; }';
  const saved = (0, eval)(src + 'shortStagingName');
  for (const mib of [1, 4, 16]) {
    const padding = '/*' + 'x'.repeat(mib * 1024 * 1024) + '*/';
    if ((0, eval)(padding + src + 'shortStagingName()') !== 41 ||
        new Function('x', padding + 'return x + 1')(saved()) !== 42 ||
        (0, eval)('shortStagingName()') !== 41) throw Error('large dynamic source at ' + mib + ' MiB');
  }
}
console.log('large dynamic sources preserve linked names');
