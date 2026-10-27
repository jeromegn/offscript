use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn switch_selects_cases_in_order_and_owns_case_lexical_scope() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('switch: ' + message); }
      function key(label, value) { trace += label; return value; }

      var trace = '', output = '';
      switch (2) {
        case key('a', 1): output += 'a'; break;
        default: output += 'd';
        case key('b', 2): output += 'b';
        case key('c', 3): output += 'c';
      }
      check(trace === 'ab' && output === 'bc', 'selector order and fall-through from matching case');

      trace = ''; output = '';
      switch (9) {
        case key('a', 1): output += 'a';
        default: output += 'd';
        case key('b', 2): output += 'b';
      }
      check(trace === 'ab' && output === 'db', 'default is a fallback at its source position');
      output = '';
      switch (0) { default: output = 'only default'; }
      switch (0) { case 1: output = 'wrong case'; }
      switch (0) {}
      check(output === 'only default', 'default-only, unmatched and empty switches');

      var loopIndex = 0;
      while (loopIndex < 3) {
        switch (loopIndex) {
          case 0: loopIndex++; continue;
          case 1: loopIndex++; continue;
          default: loopIndex++; continue;
        }
      }
      check(loopIndex === 3, 'unlabeled continue in switch targets enclosing loop');

      var leaked = false;
      switch (0) { default: let switchLocal = 1; class SwitchClass {}; }
      try { switchLocal; } catch (error) { leaked = error instanceof ReferenceError; }
      check(leaked, 'let binding does not escape switch');
      leaked = false;
      try { SwitchClass; } catch (error) { leaked = error instanceof ReferenceError; }
      check(leaked, 'class binding does not escape switch');

      var selectorSentinel = {}, selectorScopeRestored = false;
      function throwSwitchDiscriminant() { throw selectorSentinel; }
      function checkSwitchDiscriminantCleanup() {
        var outerValue = 7;
        try {
          switch (throwSwitchDiscriminant()) { case 0: let discriminantLocal = 1; }
        } catch (error) {
          selectorScopeRestored = error === selectorSentinel && outerValue === 7;
        }
      }
      checkSwitchDiscriminantCleanup();
      check(selectorScopeRestored, 'throwing discriminant leaves outer scope intact');

      var abruptScopeRestored = false, sentinel = {};
      try {
        switch (0) { case 0: let switchAbruptLocal = 1; throw sentinel; }
      } catch (error) {
        if (error !== sentinel) throw error;
        try { switchAbruptLocal; } catch (referenceError) {
          abruptScopeRestored = referenceError instanceof ReferenceError;
        }
      }
      check(abruptScopeRestored, 'switch scope is restored on throw');

      var nestedThrowHandled = false, nestedScopeUsable = false;
      switch (0) {
        case 0:
          let nestedSwitchLocal = 3;
          try { throw sentinel; }
          catch (error) { nestedThrowHandled = error === sentinel; }
          nestedScopeUsable = nestedSwitchLocal === 3;
      }
      check(nestedThrowHandled && nestedScopeUsable, 'caught nested throw preserves switch environment');

      var tdz = false;
      try {
        switch (1) {
          case switchTdz: break;
          case 0: let switchTdz = 1;
        }
      } catch (error) { tdz = error instanceof ReferenceError; }
      check(tdz, 'all case lexical names are instantiated before selectors');

      var hoisted = 0;
      switch (7) {
        case switchFunction(): hoisted = switchFunction(); break;
        case 0: function switchFunction() { return 7; }
      }
      check(hoisted === 7, 'switch function declaration is instantiated before case tests');
      print('switch semantics ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "switch semantics ok\n"
    );
}

#[test]
fn duplicate_switch_lexicals_are_rejected() {
    let source = "switch (0) { case 0: let duplicate; default: const duplicate = 1; }";
    assert!(compile_javascript(source).is_err());
}
