var captures = [];
function makeContext(seed) {
    var outer = seed;
    var object = {
        value: seed,
        method(delta) { var temporary = this.value + delta; return temporary + outer; },
        get doubled() { var temporary = this.value * 2; return temporary + outer; },
        set doubled(value) { var temporary = value / 2; this.value = temporary + outer; },
        ['computed' + seed](delta) { var temporary = delta + outer; return temporary + this.value; }
    };
    var named = function recurse(value) { if (value === 0) return outer; return recurse(value - 1) + 1; };
    var concise = value => (this.value + arguments[0] + outer + value);
    var block = value => { var temporary = this.value + arguments[0]; return temporary + outer + value; };
    var target = () => { var temporary = new.target; return temporary === makeContext; };
    captures.push([object, named, concise, block, target]);
    return object;
}
var receiver = {value: 10};
for (var i = 0; i < 4; i++) makeContext.call(receiver, i + 1);
var made = new makeContext(5);
for (var j = 0; j < captures.length; j++) {
    var item = captures[j];
    print(item[0].method(2) + " " + item[1](3) + " " + item[0].doubled + " " + item[4]());
    if (j < 4) print(item[2](3) + " " + item[3](3));
    item[0].doubled = 20;
    print(item[0].value + " " + item[0]['computed' + (j + 1)](2));
}
class ContextBase {
    constructor(value) { var temporary = value + 1; this.value = temporary; }
    method(value) { var temporary = value + this.value; return temporary + 1; }
}
class ContextChild extends ContextBase {
    #value = 4;
    constructor(value) { super(value); this.extra = value + 2; }
    method(value) { var temporary = super.method(value); return temporary + this.#value; }
    static #private = 9;
    static privateValue(value) { var temporary = this.#private + value; return temporary + 1; }
    arrow() { return value => { var temporary = super.method(value); return temporary + this.#value; }; }
}
var child = new ContextChild(2);
var oldArrow = child.arrow();
for (var k = 0; k < 4; k++) print(child.method(k) + " " + ContextChild.privateValue(k) + " " + oldArrow(k));
print(child.extra + " " + child.value + " " + (oldArrow.toString().indexOf('super.method') >= 0));
var unicode = {['é😀'](x) { var temporary = x + 1; return temporary * 2; }};
print(unicode['é😀'](4) + " " + (unicode['é😀'].toString().indexOf("['é😀']") >= 0));
var prefix = 'é😀'; function afterUnicode(value) { var temporary = value + prefix.length; return temporary * 2; }
print(afterUnicode(4));
function contextTag(parts) { return parts; }
function contextTemplate(value) { var temporary = value + 1; return contextTag`first${temporary}last`; }
var firstTemplate = contextTemplate(1);
for (var templateIndex = 0; templateIndex < 4; templateIndex++) print(firstTemplate === contextTemplate(templateIndex));
function nativeBlocks(seed) {
    var result;
    if (seed) {
        let SameName = class { value() { var temporary = seed + 1; return temporary * 2; } };
        result = new SameName();
    } else {
        let SameName = class { value() { var temporary = seed + 2; return temporary * 3; } };
        result = new SameName();
    }
    return result;
}
for (var blockIndex = 0; blockIndex < 4; blockIndex++) print(nativeBlocks(blockIndex & 1).value());

class PrivateReaderBase {}
class PrivateReader extends PrivateReaderBase {
    #value = 7;
    constructor(object) {
        let read = () => { var temporary = object.#value; return temporary + 1; };
        let result = object ? read() : 0;
        super();
        this.read = read;
        this.result = result;
    }
}
var readerFirst = new PrivateReader();
var readerSecond = new PrivateReader(readerFirst);
var readerThird = new PrivateReader(readerFirst);
print(readerFirst.result + " " + readerSecond.result + " " + readerThird.result + " " + readerThird.read());
