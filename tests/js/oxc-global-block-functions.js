// Sloppy global Annex B declarations have separate block and var bindings.
function same(actual, expected, label) {
    if (actual !== expected) throw new Error(label);
}
var originalBlock, changedBlock;
same(blockFunction, undefined, 'var exists before block entry');
{
    same(typeof blockFunction, 'function', 'block initialized on entry');
    same(globalThis.blockFunction, undefined, 'var awaits declaration evaluation');
    function blockFunction() {
        originalBlock = blockFunction;
        blockFunction = 123;
        changedBlock = blockFunction;
        return 'block';
    }
    same(globalThis.blockFunction, blockFunction, 'declaration copies function');
}
same(blockFunction(), 'block', 'var gets function');
same(originalBlock(), 'block', 'closure sees lexical function');
same(changedBlock, 123, 'closure writes lexical binding');
same(blockFunction(), 'block', 'closure leaves global var unchanged');

// The value at the declaration, including earlier writes, is copied only once.
var replacement = function () { return 'replacement'; };
{
    same(copiedFunction(), 'initial', 'second block initialized on entry');
    copiedFunction = replacement;
    same(globalThis.copiedFunction, undefined, 'early write stays in block');
    function copiedFunction() { return 'initial'; }
    same(globalThis.copiedFunction, replacement, 'copy current lexical value');
    copiedFunction = 456;
}
same(copiedFunction, replacement, 'later write does not change var');

var savedIf, savedSwitch;
if (true) function ifFunction() {
    savedIf = ifFunction;
    ifFunction = 321;
    return 'if';
}
same(ifFunction(), 'if', 'if function callable');
same(savedIf(), 'if', 'if closure reads lexical binding');
same(ifFunction(), 'if', 'if closure leaves var unchanged');
switch (1) {
case 1:
    same(typeof switchFunction, 'function', 'switch initialized on entry');
    same(globalThis.switchFunction, undefined, 'switch var awaits declaration');
    function switchFunction() {
        savedSwitch = switchFunction;
        switchFunction = 789;
        return 'switch';
    }
}
same(switchFunction(), 'switch', 'switch function callable');
same(savedSwitch(), 'switch', 'switch closure reads lexical binding');
same(switchFunction(), 'switch', 'switch closure leaves var unchanged');
if (false) function skippedFunction() { return 'skipped'; }
same(skippedFunction, undefined, 'skipped declaration leaves var undefined');
print('ok');
