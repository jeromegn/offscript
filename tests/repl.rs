use ferroscript::repl::Repl;

#[test]
fn global_records_observe_lexicals_declared_by_later_cells() {
    let mut repl = Repl::new(Some(2 * 1024 * 1024)).unwrap();
    for (name, expected) in [
        ("setup", "global record cross-script setup ok\n"),
        ("shadow", "global record cross-script shadow ok\n"),
    ] {
        let source = std::fs::read_to_string(format!("tests/js/global-record-cross-script-{name}.js")).unwrap();
        assert_eq!(repl.evaluate(&source).unwrap(), expected);
    }
    assert_eq!(repl.evaluate("console.log(readCrossScriptRecord()); console.log(readCrossScriptClass() === CrossScriptClass);").unwrap(), "43\ntrue\n");
}

#[test]
fn cells_retain_state_functions_and_identity_without_replay() {
    let mut r = Repl::new(Some(2 * 1024 * 1024)).unwrap();
    assert_eq!(r.evaluate("let n=0; function bump(){n++;return n;} var o={name:'first'};var alias=o; console.log('once');").unwrap(),"once\n");
    assert_eq!(
        r.evaluate("console.log(bump()); o.name='second'; console.log(o===alias);")
            .unwrap(),
        "1\ntrue\n"
    );
    assert_eq!(
        r.evaluate("console.log(bump()); console.log(alias.name);")
            .unwrap(),
        "2\nsecond\n"
    );
    assert_eq!(r.evaluate("var stable=7; function oldRead(o,k){return o[k];} function oldThrow(){throw new Error('old error');} var map=new Map(); map.set(o,42); var sym=Symbol('key'); o[sym]='symbol value';").unwrap(), "");
    assert_eq!(r.evaluate("var stable; console.log(stable); o.brandNewProperty='new name'; console.log(oldRead(o,'brandNewProperty')); console.log(map.get(alias)); console.log(alias[sym]); try {oldThrow();} catch(e){console.log(e.message);}").unwrap(), "7\nnew name\n42\nsymbol value\nold error\n");
    assert!(r.evaluate("let = ;").is_err());
    assert!(r.evaluate("o?.name;").is_ok()); // Optional chaining is supported.
    let error = r
        .evaluate("n=10; throw new Error('cell error');")
        .unwrap_err();
    assert!(format!("{error:#}").contains("cell error"));
    assert_eq!(
        r.evaluate("console.log(bump()); console.log(alias.name);")
            .unwrap(),
        "11\nsecond\n"
    );
    assert!(r.evaluate("async function nope(){};").is_err());
}

#[test]
fn tagged_templates_keep_site_identity_across_cells() {
    let mut r = Repl::new(Some(2 * 1024 * 1024)).unwrap();
    assert_eq!(r.evaluate("function tag(t){return t;} function old(){return tag`same`;} var saved=old(); console.log(old()===saved);").unwrap(), "true\n");
    assert_eq!(r.evaluate("var other=tag`same`; console.log(other===saved); function newer(){return tag`same`;} var next=newer(); console.log(newer()===next);").unwrap(), "false\ntrue\n");
    assert_eq!(r.evaluate("console.log(old()===saved); console.log(newer()===next); console.log(old()===newer());").unwrap(), "true\ntrue\nfalse\n");
}

#[test]
fn regular_expressions_share_the_first_cells_engine() {
    let mut r = Repl::new(Some(2 * 1024 * 1024)).unwrap();
    assert_eq!(r.evaluate("var r=/a(b)?/g; console.log(String(r.exec('xab')));").unwrap(), "ab,b\n");
    assert_eq!(
        r.evaluate("console.log(r.lastIndex); console.log(r.exec('xab')); console.log('abcab'.match('b.')[0]); console.log('q1w2'.replace(/\\d/g, '#'));")
            .unwrap(),
        "3\nnull\nbc\nq#w#\n"
    );
    assert_eq!(r.evaluate("var s=/(?<n>z)/; console.log(s.exec('az').groups.n); console.log(r.test('ab'));").unwrap(), "z\ntrue\n");
    assert_eq!(r.evaluate("console.log(s.exec('zz').index); console.log('a.b'.split(/\\./).length);").unwrap(), "0\n2\n");
}

#[test]
fn encoded_data_literals_keep_values_and_names_across_cells() {
    let mut r = Repl::new(Some(2 * 1024 * 1024)).unwrap();
    let values = (0..300).map(|value| value.to_string()).collect::<Vec<_>>().join(",");
    let literal = format!("({{ text: 'retained-é', list: [{values}], nested: {{ value: -0 }} }})");
    assert_eq!(r.evaluate(&format!("var encoded = {literal}; var saved = encoded; console.log(encoded.text, encoded.list[299]); if (!Object.is(encoded.nested.value, -0)) throw new Error('initial -0');")).unwrap(), "retained-é 299\n");
    assert_eq!(r.evaluate("var keyed = {}; keyed[encoded.text] = 7; encoded.list[0] = 'changed'; console.log(encoded === saved, keyed['retained-é'], Object.is(encoded.nested.value, -0));").unwrap(), "true 7 true\n");
    assert_eq!(r.evaluate(&format!("var fresh = {literal}; console.log(saved.text, saved.list[0], fresh.list[0], fresh !== saved, fresh.nested !== saved.nested, keyed[fresh.text]);")).unwrap(), "retained-é changed 0 true true 7\n");
}

#[test]
fn encoded_data_literals_preserve_prior_map_local_keys() {
    let mut r = Repl::new(Some(2 * 1024 * 1024)).unwrap();
    r.evaluate("var key = 'q'.repeat(80) + 'MapLocal'; var old = {}; old[key] = 11;").unwrap();
    let key = format!("{}MapLocal", "q".repeat(80));
    let values = (0..300).map(|value| value.to_string()).collect::<Vec<_>>().join(",");
    assert_eq!(r.evaluate(&format!("var fresh = {{ '{key}': 7, list: [{values}] }}; console.log(old[key], fresh[key], Object.keys(fresh)[0] === key);")).unwrap(), "11 7 true\n");
    assert_eq!(r.evaluate("fresh[key] = 9; console.log(old[key], fresh[key], Object.keys(fresh).length); delete fresh[key]; console.log(key in fresh, old[key]);").unwrap(), "11 9 2\nfalse 11\n");
}

#[test]
fn constructors_keep_cell_local_caches_and_captured_state() {
    let mut r = Repl::new(Some(2 * 1024 * 1024)).unwrap();
    assert_eq!(r.evaluate(r#"
        var constructions = 0;
        function Item(label) { this.label = label; constructions++; }
        Item.prototype.read = function () { return this.label; };
        function makeItem(label) { return new Item(label); }
        var original = makeItem('old'), alias = original;
        console.log(constructions, original.read());
    "#).unwrap(), "1 old\n");
    assert_eq!(r.evaluate(r#"
        class Counter {
            count = 0;
            kind = 'counter';
            constructor(start) { this.count = start; constructions++; }
            increment() { return ++this.count; }
        }
        function capturedFactory(step) {
            let total = 0;
            return function () { total += step; return new Counter(total); };
        }
        var factory = capturedFactory(3), first = factory(), saved = first;
        first.extra = 'retained';
        console.log(constructions, first.increment(), first.kind, original === alias);
    "#).unwrap(), "2 4 counter true\n");
    assert_eq!(r.evaluate(r#"
        Item.prototype = { read: function () { return 'new ' + this.label; } };
        var newer = makeItem('later'), direct = new Item('direct'), second = factory();
        original.label = 'mutated';
        console.log(constructions, newer.read(), direct.read(), original.read());
        console.log(second.count, first === saved, first.extra, first.count);
    "#).unwrap(), "5 new later new direct mutated\n6 true retained 4\n");
    assert_eq!(r.evaluate(r#"
        var third = factory();
        console.log(constructions, third.count, third !== second, alias.label);
        console.log(first.increment(), second.increment(), saved === first);
    "#).unwrap(), "6 9 true mutated\n5 7 true\n");
}
