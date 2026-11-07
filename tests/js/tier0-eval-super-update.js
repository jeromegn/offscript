var superUpdateEval = globalThis.eval;
if (typeof superUpdateEval === 'function') {
    superUpdateEval(`
class EvalSuperBase {
    add(value) { this.value += value; }
    get prop() { return this.value; }
    set prop(value) { this.value = value; }
}
class EvalSuperDerived extends EvalSuperBase {
    test() { eval('super.add(3); super.prop++'); }
}
var evalSuperInstance = new EvalSuperDerived();
evalSuperInstance.value = 0;
evalSuperInstance.test();
if (evalSuperInstance.value !== 4) throw new Error('eval super update');
`);
}
