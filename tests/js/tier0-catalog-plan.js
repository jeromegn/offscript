var catalogGlobal = 7;
function catalogFactory(input) {
    var root = input + catalogGlobal;
    let shadow = 100;
    function declared(value) {
        let shadow = value + root;
        return function named(delta) {
            return shadow + delta + catalogGlobal;
        };
    }
    return [declared, (delta) => {
        let local = delta + root;
        return () => local + arguments[0] + shadow;
    }];
}
var first = catalogFactory(3);
var retained = first[0](5);
print(retained(2) + " " + first[1](4)());
print(catalogFactory(9)[0](1)(3) + " " + retained(2));
function catalogNative(input) {
    var root = input + catalogGlobal;
    class Child {
        #field = root;
        method(delta) {
            let local = delta + this.#field;
            return () => local + root + catalogGlobal;
        }
    }
    return new Child();
}
var instance = catalogNative(2);
var oldArrow = instance.method(4);
print(oldArrow() + " " + instance.method(5)() + " " + oldArrow());
function catalogDerived() {
    class Base { method() { return catalogGlobal; } }
    return class Child extends Base {
        constructor(value) {
            var saved = () => new.target;
            super();
            this.saved = saved;
            this.value = value;
        }
        method() { return () => super.method() + this.value; }
    };
}
var CatalogChild = catalogDerived();
var child = new CatalogChild(6);
print(child.method()() + " " + (child.saved() === CatalogChild));
print(new CatalogChild(8).method()() + " " + child.method()());
