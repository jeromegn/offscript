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
