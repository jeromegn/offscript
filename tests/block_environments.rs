use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn lexical_blocks_restore_outer_scopes_on_every_completion() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('block environment'); }
      var before, inside, after, value=1;
      before=function(){return value;};
      { let value=2; inside=function(){return value;}; var shared=5; }
      after=function(){return value;};
      check(before()===1 && inside()===2 && after()===1 && shared===5);
      var outer=10, caught, captured;
      try { { let outer=20; captured=function(){return outer;}; throw 7; } }
      catch(e) { caught=outer; }
      check(caught===10 && captured()===20);
      function early() {
        let a=11;
        try { { let a=22; return function(){return a;}; } }
        finally { check(a===11); }
      }
      var returned=early(); check(returned()===22);
      var n=100, trace='';
      for(var i=0;i<4;i++) {
        { let n=i; trace+=n; if(i===0) continue; if(i===2) break; }
        check(n===100);
      }
      check(trace==='012' && n===100);
      { const value=3; check(value===3); }
      check(value===1);
      print('block environments ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "block environments ok\n");
}

#[test]
fn lexical_blocks_survive_async_suspension_and_restore_on_rejection() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('async block environment'); }
      var outer=1;
      async function run() {
        { let outer=2; await 0; check(outer===2); }
        check(outer===1);
        try { { let outer=3; await Promise.reject('bad'); } }
        catch(e) { check(e==='bad' && outer===1); }
        return outer;
      }
      run().then(function(value){check(value===1); print('async block environments ok');});
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "async block environments ok\n");
}

#[test]
fn block_functions_capture_lexical_bindings_and_follow_annex_b_timing() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('block function'); }
      function sloppy() {
        var readOuter=function(){return typeof local;}, before, inside;
        {
          let x=7;
          before=readOuter();
          inside=local();
          function local(){return x;}
        }
        check(before==='undefined' && inside===7 && readOuter()==='function');
        return local();
      }
      function strict() {
        'use strict';
        var captured;
        {
          let x=9;
          captured=local;
          function local(){return x;}
        }
        check(typeof local==='undefined');
        return captured();
      }
      check(sloppy()===7 && strict()===9);
      print('block function ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "block function ok\n");
}

#[test]
fn annex_b_block_functions_inside_catch_update_the_var_environment() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('Annex B catch function'); }
      var f;
      try { throw null; }
      catch (f) {
        { function f() { return 123; } }
        check(f === null);
      }
      check(typeof f === 'function' && f() === 123);
      var skippedBlock;
      try {
        try { throw 0; }
        catch (error) { throw 1; { function skippedBlock() { return 5; } } }
      } catch (error) {}
      check(typeof skippedBlock === 'undefined');
      function hoistedBlockFunction() {
        if (false) { function neverEntered() { return 6; } }
        return neverEntered;
      }
      check(hoistedBlockFunction() === undefined);
      function sloppy() {
        var g = 'outer';
        try { throw null; }
        catch (g) {
          { function g() { return 456; } }
          check(g === null);
        }
        return g;
      }
      check(typeof sloppy() === 'function' && sloppy()() === 456);
      var directCatch = 0;
      try { throw 1; }
      catch (directCatch) {
        var directCatch = 2;
        check(directCatch === 2);
      }
      check(directCatch === 0);
      var destructuredCatch = 'outer';
      try { throw { destructuredCatch: 3 }; }
      catch ({ destructuredCatch }) {
        { function destructuredCatch() { return 4; } }
        check(destructuredCatch === 3);
      }
      check(destructuredCatch === 'outer');
      try { throw 0; }
      catch (error) {
        let catchLexical = 13;
        { function catchLexical() { return 14; } }
        check(catchLexical === 13);
      }
      let outerLexical = 1;
      { function outerLexical() { return 2; } }
      check(outerLexical === 1);
      function parameterConflict(value) {
        { function value() { return 3; } }
        return value;
      }
      check(parameterConflict(4) === 4);
      function defaultParameterConflict(value = 9) {
        { function value() { return 10; } }
        return value;
      }
      check(defaultParameterConflict() === 9);
      function destructuredParameterConflict({ value }) {
        { function value() { return 11; } }
        return value;
      }
      check(destructuredParameterConflict({ value: 12 }) === 12);
      function nestedLexicalConflict() {
        { let hidden = 5; { function hidden() { return 6; } } }
        return typeof hidden;
      }
      check(nestedLexicalConflict() === 'undefined');
      function lexicalLoopConflict() {
        for (let loopName = 0; loopName < 1; loopName++) {
          { function loopName() { return 15; } }
        }
        return typeof loopName;
      }
      check(lexicalLoopConflict() === 'undefined');
      function lexicalForOfConflict() {
        for (let item of [16]) { { function item() { return 17; } } }
        return typeof item;
      }
      check(lexicalForOfConflict() === 'undefined');
      let switchLexical = 7;
      switch (0) {
        case 0: { function switchLexical() { return 8; } }
      }
      check(switchLexical === 7);
      print('Annex B catch functions ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Annex B catch functions ok\n");
}

#[test]
fn annex_b_catch_parameter_exceptions_preserve_early_errors() {
    for source in [
        // Annex B.3.5 permits a var collision only for a simple catch binding.
        "try { throw { f: 1 }; } catch ({ f }) { var f; }",
        // Catch-body lexical declarations still conflict with var declarations.
        "try { throw 0; } catch (e) { let f; var f; }",
    ] {
        assert!(compile_javascript(source).is_err(), "accepted invalid source: {source}");
    }
}
