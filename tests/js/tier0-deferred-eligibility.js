// Unsupported leaf bodies keep their preparation-time native boundary.
// Supported contextual owners keep their bytecode rather than failing a
// source-only first-call reparse without the enclosing class environment.
function duplicate(a, a) { return a; }
function special(arguments) { return arguments; }
var self = function named(n) { return n ? named(n - 1) + 1 : 0; };
function nativeLeaf() { return 1n; }
class Base { value(n) { return n + 1; } }
class Context extends Base {
    #value = 2;
    set #write(n) { this.#value = n; }
    make() { return n => super.value(n) + this.#value; }
    write(n) { this.#write = n; return this.#value; }
}
var context = new Context();
print([duplicate(1, 2), special(3), self(4), nativeLeaf() === 1n].join(" "));
print([context.make()(5), context.write(9), context.make()(5)].join(" "));
