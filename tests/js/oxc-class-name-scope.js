function same(actual, expected, label) {
    if (actual !== expected) throw new Error(label);
}
function immutable(write, label) {
    var threw = false;
    try { write(); } catch (error) { threw = error instanceof TypeError; }
    same(threw, true, label);
}

// Oxc gives a declaration one symbol, but its class-side name is a
// separate immutable binding, including inside heritage-created closures.
class ClassName {
    read() { return ClassName; }
    write() { ClassName = null; }
}
var original = ClassName;
ClassName = null;
same(ClassName, null, 'outer declaration stays mutable');
same(original.prototype.read(), original, 'method retains inner name');
immutable(function () { original.prototype.write(); }, 'method name is immutable');

var readHeritage, writeHeritage;
class HeritageName extends (
    readHeritage = function () { return HeritageName; },
    writeHeritage = function () { HeritageName = null; }
) {
    read() { return HeritageName; }
}
var heritageOriginal = HeritageName;
HeritageName = null;
same(readHeritage(), heritageOriginal, 'heritage closure retains inner name');
immutable(writeHeritage, 'heritage name is immutable');
same(heritageOriginal.prototype.read(), heritageOriginal, 'derived method retains name');

var readBlock;
{
    class BlockName { read() { return BlockName; } }
    var blockOriginal = BlockName;
    readBlock = function () { return BlockName; };
    BlockName = null;
    same(blockOriginal.prototype.read(), blockOriginal, 'block method inner name');
}
same(readBlock(), null, 'block outer binding remains independent');

var expression = class ExpressionName { read() { return ExpressionName; } };
same(expression.prototype.read(), expression, 'expression name');

var staticName, staticPrivate;
class StaticName {
    static #value = 23;
    static {
        staticName = StaticName;
        staticPrivate = StaticName.#value;
    }
}
same(staticName, StaticName, 'static block sees initialized inner name');
same(staticPrivate, 23, 'static private access uses inner name');
print('class name scopes ok');
