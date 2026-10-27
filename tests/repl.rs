use ferroscript::repl::Repl;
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
