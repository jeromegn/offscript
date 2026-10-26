use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn deferred_function_prototypes_preserve_reflection_mutation_construction_and_closures() {
    let artifact=compile_javascript(r#"
        function check(ok) { if (!ok) throw new Error('prototype assertion'); }
        function make(n) { return function F(x) { this.x=x; return n; }; }
        var f=make(7), g=make(8);
        check(f()===7 && g()===8);
        check(f.prototype!==g.prototype && f.prototype.constructor===f);
        var old=f.prototype;
        f.extra=1;
        check(f.prototype===old && f.extra===1);
        var names=Object.getOwnPropertyNames(f);
        check(names.indexOf('prototype')>=0 && names.indexOf('prototype')<names.indexOf('extra'));
        var descriptor=Object.getOwnPropertyDescriptor(f,'prototype');
        check(descriptor.value===old && descriptor.writable);
        var x=new f(42);check(x.x===42 && Object.getPrototypeOf(x)===old);
        var replacement={tag:9};g.prototype=replacement;
        var y=new g(5);check(y.x===5 && Object.getPrototypeOf(y)===replacement);
        var h=make(11);h.first=3;check(h.prototype.constructor===h);
        var bound=h.bind({});check(bound()===11);
        check(h.prototype.constructor===h);
        var k=make(12);var sym=Symbol('key');k[sym]=4;check(k[sym]===4 && k.prototype.constructor===k);
        var d=make(13), configurable=Object.getOwnPropertyDescriptor(d,'prototype').configurable;
        var deleted=delete d.prototype;check(deleted===configurable);
        d.extra=1;if(deleted)check(d.prototype===undefined);else check(d.prototype.constructor===d);
        var c=make(14);Object.defineProperty(c,'prototype',{value:replacement});check(c.prototype===replacement);
        console.log('function prototypes ok');
    "#).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "function prototypes ok\n"
    );
}
