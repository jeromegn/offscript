//! When `instanceof` forgets its constructors (docs/instanceof-memo.md). The
//! answers are covered by `tests/js/instanceof-memo-*.js`. JavaScript cannot
//! see how often they are proved again.

/// The epoch after a script that starts with two remembered classes.
fn epoch(body: &str) -> i32 {
    let unit = crate::units::testing::unit(&format!(
        "class A {{}} class B extends A {{}}
         const v = new B();
         function check(n) {{ for (let i = 0; i < 4; i++) if (!(v instanceof B) || 1 instanceof B) throw new Error('check ' + n); }}
         check(1);
         {body}"
    ));
    let (mut store, runtime, result) = crate::units::testing::start(Default::default(), &unit, false);
    assert!(result.is_ok_and(|code| code == 0), "{body}: {}", String::from_utf8_lossy(&store.data().stdout));
    runtime.get_global(&mut store, "global/fs_hook_epoch").unwrap().get(&mut store).i32().unwrap()
}

#[test]
fn only_what_a_constructor_depends_on_invalidates_it() {
    let start = epoch("");
    assert!(start > 0);
    // A function gets a parent, or an unchecked class another one.
    assert_eq!(epoch("for (let i = 0; i < 100; i++) Object.setPrototypeOf(() => {}, A); check(2);"), start);
    assert_eq!(epoch("class C {} Object.setPrototypeOf(C, B); check(2);"), start);
    // The same parent again is no change.
    assert_eq!(epoch("Object.setPrototypeOf(B, A); check(2);"), start);
    // A was never on the right of `instanceof`, but B depends on it.
    assert_eq!(epoch("Object.setPrototypeOf(A, () => {}); check(2);"), start + 1);
    assert_eq!(epoch("Object.setPrototypeOf(B, Function.prototype); check(2);"), start + 1);
    // An ordinary function is remembered too, with its writable `prototype`.
    let older = "function F() {} let f = new F();
        const is = (v) => v instanceof F;
        for (let i = 0; i < 4; i++) if (!is(f) || is({}) || is(1)) throw new Error('F');";
    assert_eq!(epoch(&format!("{older} Object.setPrototypeOf(F, () => {{}}); if (!is(f)) throw new Error('moved');")), start + 1);
    // A new `prototype`, or another position for it, invalidates nothing.
    assert_eq!(epoch(&format!("{older}
        for (let i = 0; i < 100; i++) {{ F.prototype = {{}}; if (is(f)) throw new Error('old'); f = new F(); if (!is(f)) throw new Error('new'); }}
        delete F.length; if (!is(f)) throw new Error('shifted');
        F.extra = 1; delete F.name; if (!is(f) || is({{}})) throw new Error('shifted again');")), start);
    // Any new hook counts, wherever it is.
    assert_eq!(epoch("Object.defineProperty({}, Symbol.hasInstance, { value: null }); check(2);"), start + 1);
}
