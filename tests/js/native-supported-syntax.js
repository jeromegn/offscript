function checkSupported(value, message) {
    if (!value) throw new Error(message);
}
class SupportedBase { constructor() { this.value = 23; } }
class SupportedDerived extends SupportedBase {
    constructor() { const initialize = () => super(); initialize(); }
}
checkSupported(new SupportedDerived().value === 23, 'arrow super initializes receiver');
class SupportedPrivate {
    #value = 7;
    read(value) { return value?.#value; }
}
var supportedPrivate = new SupportedPrivate();
checkSupported(supportedPrivate.read(supportedPrivate) === 7, 'optional private value');
checkSupported(supportedPrivate.read(null) === undefined, 'optional private short circuit');
var supportedBrandThrew = false;
try { supportedPrivate.read({}); } catch (error) { supportedBrandThrew = error instanceof TypeError; }
checkSupported(supportedBrandThrew, 'optional private brand check');
var supportedDeleteKey = 0;
class SupportedDelete extends SupportedBase {
    constructor() { super(); const remove = () => delete super[(supportedDeleteKey++, 'value')]; remove(); }
}
var supportedDeleteThrew = false;
try { new SupportedDelete(); } catch (error) { supportedDeleteThrew = error instanceof ReferenceError; }
checkSupported(supportedDeleteThrew && supportedDeleteKey === 1, 'derived arrow delete super');
var supportedDisposals = 0;
var supportedResource = {[Symbol.dispose]: function () { supportedDisposals++; }};
for (using resource = supportedResource; false;) { throw new Error('loop body'); }
checkSupported(supportedDisposals === 1, 'classic using loop disposal');
if (true) function supportedAnnexIf() { return 37; }
checkSupported(supportedAnnexIf() === 37, 'Annex B if function');
checkSupported('abc'.search('\\d') === -1 && 'abc'.match('a.c')[0] === 'abc', 'regexp protocol fallback');
