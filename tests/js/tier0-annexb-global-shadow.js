function expectAnnexUnbound(callback) {
    var threw = false;
    try { callback(); } catch (error) {
        if (!(error instanceof ReferenceError)) throw error;
        threw = true;
    }
    if (!threw) throw new Error('blocked Annex B global was declared');
}
expectAnnexUnbound(function () { annexBlockedGlobal; });
{
    let annexBlockedGlobal = 123;
    { function annexBlockedGlobal() {} }
}
expectAnnexUnbound(function () { annexBlockedGlobal; });
if (typeof annexBlockedGlobal !== 'undefined') throw new Error('blocked global typeof');
expectAnnexUnbound(function () { annexBlockedSwitch; });
{
    let annexBlockedSwitch = 123;
    switch (0) { case 0: function annexBlockedSwitch() {} }
}
expectAnnexUnbound(function () { annexBlockedSwitch; });
