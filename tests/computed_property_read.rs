use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn computed_reads_check_receivers_before_coercing_keys() {
    let source = r#"
        function check(value, message) { if (!value) throw new Error(message); }
        for (let base of [null, undefined]) {
            let evaluations = 0, coercions = 0;
            let key = { toString() { coercions++; throw new Error('key coercion'); } };
            try { base[(evaluations++, key)]; throw new Error('missing TypeError'); }
            catch (e) { check(e instanceof TypeError, 'receiver TypeError'); }
            check(evaluations === 1 && coercions === 0, 'evaluation order');
            let abrupt = new Error('expression');
            try { base[(() => { throw abrupt; })()]; }
            catch (e) { check(e === abrupt, 'key expression precedes receiver check'); }
        }
        let conversions = 0;
        let key = { toString() { conversions++; return 'toString'; } };
        check(typeof (42)[key] === 'function' && conversions === 1, 'number prototype');
        check(typeof (true)[key] === 'function' && conversions === 2, 'boolean prototype');
        check(typeof (1n)[key] === 'function' && conversions === 3, 'bigint prototype');
        let symbol = Symbol('key');
        Number.prototype[symbol] = 73;
        check((42)[symbol] === 73, 'symbol key on number');
        check('abc'[1] === 'b' && [4, 5][1] === 5, 'existing fast paths');
        print('computed property reads ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_bindings: optimized,
                optimize_lookups: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "computed property reads ok\n"
        );
    }
}
