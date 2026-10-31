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
