var packedObjects = [{ sharedName: 1 }];
var packedOriginal = packedObjects[0];
function packedRead(value) { return packedOriginal.sharedName + value; }
// LINKED SCRIPT
packedObjects.push({ sharedName: 2, otherName: 'second' });
var packedSaved = packedRead;
// LINKED SCRIPT
// Interleave run-time property-name allocations with independent links.
for (var packedIndex = 0; packedIndex < 200; packedIndex++) {
    packedObjects[1]['runtimeName' + packedIndex] = packedIndex;
}
// LINKED SCRIPT
var packedOrder = { alpha: 1, beta: 2 };
Object.defineProperty(packedOrder, 'gamma', { value: 3, enumerable: true });
// LINKED SCRIPT
packedOriginal.sharedName = 40;
packedObjects.push({ sharedName: 3, text: 'literal survives later links' });
// LINKED SCRIPT
function packedLater() { return packedObjects[2].text; }
// LINKED SCRIPT
if (packedSaved(2) !== 42 || packedOriginal !== packedObjects[0]) throw new Error('packed closure identity');
if (packedObjects[1].runtimeName199 !== 199) throw new Error('packed runtime names');
if (Object.keys(packedOrder).join(',') !== 'alpha,beta,gamma') throw new Error('packed property order');
if (packedLater() !== 'literal survives later links') throw new Error('packed literal data');
print('packed scripts passed');
