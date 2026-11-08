function targetCheck(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(String(actual) + ' != ' + String(expected));
}
if (typeof eval === 'function' && typeof Function === 'function') {
    var targetEval = eval;
    var Factory = targetEval(`(function Factory(value) {
        this.value = value;
        this.read = () => [new.target, this.value];
        this.nested = () => () => [new.target, this.value];
        this.defaults = (read = () => new.target) => read();
        this.ordinary = function Other() { return () => new.target; };
    })`);
    var expression = targetEval('(function Outer() { return () => new.target; })');
    var concise = targetEval('(function Outer() { return () => () => new.target; })');
    var direct = new Function('return eval("(() => () => new.target)")');
    var saved;
    for (var i = 0; i < 10; i++) {
        var Alternate = function Alternate() {};
        var item = i % 2 ? Reflect.construct(Factory, [i], Alternate) : new Factory(i);
        var expected = i % 2 ? Alternate : Factory;
        for (var j = 0; j < 8; j++) {
            targetCheck(item.read()[0], expected);
            targetCheck(item.read()[1], i);
            var nested = item.nested();
            targetCheck(nested()[0], expected);
            targetCheck(nested()[1], i);
            targetCheck(item.defaults(), expected);
            targetCheck(item.defaults(() => 42), 42);
            targetCheck(item.ordinary()(), undefined);
            targetCheck(new item.ordinary()(), item.ordinary);
            targetCheck(expression()(), undefined);
            targetCheck(new expression()(), expression);
            targetCheck(concise()()(), undefined);
            targetCheck(new concise()()(), concise);
            targetCheck(direct()()(), undefined);
            targetCheck(new direct()()(), direct);
            targetCheck(item.read.call({value: -1})[1], i);
            if (saved) targetCheck(saved[0]()[0], saved[1]);
        }
        saved = [item.nested(), expected];
        targetCheck(item.read.name, '');
        targetCheck(item.read.toString(), '() => [new.target, this.value]');
    }
}
print('oxc tiered eval new.target arrows ok');
