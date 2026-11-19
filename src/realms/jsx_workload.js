// Browser child workload. Rust supplies separate functions for each measured prefix.
var jsxStudy = (() => {
    const own = Object.prototype.hasOwnProperty;
    const reserved = {key:1, ref:1, __source:1, __self:1};
    const kind = {defaultProps:{caption:"card"}};
    const marker = Symbol.for("ferroscript.test.element");
    const owner = {current:null};
    const inputs = [], nodes = [], output = new Array(128);
    for (let i = 0; i < 100; ++i) {
        const props = {id:i, key:i, theme:i % 2 ? "light":"dark", children:"card"};
        inputs.push(props);
        const instance = {props, state:i, context:null,
            shouldComponentUpdate(value) { return value !== this.props; },
            componentDidUpdate() {}};
        nodes.push({instance, previous:props, state:i, flags:0});
    }
    const klass = {contextType:null};
    const five = {red:1, green:2, blue:3, alpha:4, width:5};
    const empty = {};
    const texts = {a:"green", b:"greed", part:"en", start:"gre"};
    texts.copy = texts.start + texts.part;
    texts.long = "x".repeat(64);
    texts.longKey = texts.long + texts.a;
    texts[texts.longKey] = 1;
    const numericObject = {};
    for (let i = 0; i < 100; ++i) numericObject[i] = i;
    const operations = [/* OPERATIONS */];
    let operation;
    return {
        prep(index) { operation = operations[index]; },
        run() {
            let row = 0;
            for (let i = 0; i < 8192; ++i) {
                output[i & 127] = operation(i, row);
                if (++row === 100) row = 0;
            }
            return output[127];
        }
    };
})();
var bench = jsxStudy;
