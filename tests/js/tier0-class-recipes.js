var savedClasses = [];
function makeFirst(value) {
    class RepeatedClassName {
        constructor(input) { this.value = input; }
        read() { return this.value + value; }
        static marker() { return value; }
    }
    savedClasses.push(RepeatedClassName);
    return RepeatedClassName;
}
function makeSecond(value) {
    class RepeatedClassName {
        constructor(input) { this.value = input; }
        read() { return this.value + value; }
        static marker() { return value; }
    }
    savedClasses.push(RepeatedClassName);
    return RepeatedClassName;
}
function makeDerivedFirst(Parent, value) {
    class RepeatedDerivedClassName extends Parent {
        read() { return super.read() + value; }
    }
    return RepeatedDerivedClassName;
}
function makeDerivedSecond(Parent, value) {
    class RepeatedDerivedClassName extends Parent {
        read() { return super.read() + value; }
    }
    return RepeatedDerivedClassName;
}
for (var round = 0; round < 3; round++) {
    var First = makeFirst(round + 1), Second = makeSecond(round + 10);
    var first = new First(2), second = new Second(3);
    print([first.read(), second.read(), First.marker(), Second.marker()].join(' '));
    print([First !== Second, First.prototype.read !== Second.prototype.read,
          First.name, First.length, Object.getOwnPropertyNames(First.prototype).join(',')].join(' '));
    var D1 = makeDerivedFirst(First, 20), D2 = makeDerivedSecond(Second, 30);
    print([new D1(2).read(), new D2(3).read(), D1 !== D2, Object.getPrototypeOf(D1) === First].join(' '));
}
print([new savedClasses[0](5).read(), new savedClasses[1](5).read()].join(' '));
var entered = 0, reentrantClass;
function reenter(Parent) {
    entered++;
    reentrantClass = makeFirst(99);
    return Parent;
}
function makeReentrant(Parent) {
    class RepeatedReentrantClassName extends reenter(Parent) {
        read() { return super.read() + 100; }
    }
    return RepeatedReentrantClassName;
}
var Reentrant = makeReentrant(savedClasses[0]);
print([new Reentrant(1).read(), entered, new reentrantClass(1).read()].join(' '));
function recipeFirst(value) {
    var RecipeClass = class {
        read() { return value; }
    };
    return RecipeClass;
}
function recipeSecond(value) {
    var RecipeClass = class {
        read() { return value + 0; }
    };
    return RecipeClass;
}
var recipeSaved = [];
for (var recipeRound = 0; recipeRound < 3; recipeRound++) {
    var RecipeFirst = recipeFirst(100 + recipeRound), RecipeSecond = recipeSecond(200 + recipeRound);
    recipeSaved.push(RecipeFirst, RecipeSecond);
    if (RecipeFirst.toString().indexOf('return value;') < 0 ||
        RecipeSecond.toString().indexOf('return value + 0;') < 0 ||
        RecipeFirst.prototype.read.toString().indexOf('return value;') < 0 ||
        RecipeSecond.prototype.read.toString().indexOf('return value + 0;') < 0) {
        throw new Error('class recipe source descriptors must stay per site');
    }
    print([new RecipeFirst().read(), new RecipeSecond().read(), RecipeFirst !== RecipeSecond,
           RecipeFirst.prototype.read !== RecipeSecond.prototype.read, RecipeFirst.name,
           RecipeFirst.length, RecipeFirst.toString().indexOf('class') === 0].join(' '));
}
print([new recipeSaved[0]().read(), new recipeSaved[1]().read()].join(' '));
