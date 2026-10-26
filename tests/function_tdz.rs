use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

fn run_both(source: &str, output: &str) {
    for optimize_bindings in [false, true] {
        let options = JavascriptOptions { optimize_bindings, ..Default::default() };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), output, "optimize_bindings={optimize_bindings}");
    }
}

#[test]
fn function_body_lexicals_shadow_before_initialization() {
    run_both(r#"
      function check(ok){if(!ok) throw new Error('function tdz');}
      var x=10, escaped;
      function f() {
        var seen=0, getter=function(){return x;};
        try { x; } catch(e) {check(e instanceof ReferenceError); seen++;}
        try { typeof x; } catch(e) {check(e instanceof ReferenceError); seen++;}
        try { getter(); } catch(e) {check(e instanceof ReferenceError); seen++;}
        try { x=1; } catch(e) {check(e instanceof ReferenceError); seen++;}
        let x=20;
        check(seen===4 && getter()===20);
        function h(){return x;}
        return h();
      }
      check(f()===20 && x===10);
      function broken(){escaped=function(){return val;}; throw 'early'; let val=1;}
      try {broken();} catch(e) {check(e==='early');}
      try {escaped(); throw 'missing error';} catch(e) {check(e instanceof ReferenceError);}
      function self(){let x=x;}
      try {self(); throw 'missing error';} catch(e) {check(e instanceof ReferenceError);}
      function lexicalArguments(){
        var before=false;
        try {arguments;} catch(e) {before=e instanceof ReferenceError;}
        let arguments=3;
        return before && arguments===3;
      }
      check(lexicalArguments());
      print('function tdz ok');
    "#, "function tdz ok\n");
}

#[test]
fn default_parameters_have_their_own_initialized_environment() {
    run_both(r#"
      function check(ok){if(!ok) throw new Error('parameter tdz');}
      var x=10, y=20;
      function self(a=a){return a;}
      function later(a=b,b=1){return a;}
      function setter(a=(b=1),b){return a;}
      function args(arguments=arguments){return arguments;}
      for (var f of [self,later,setter,args]) {
        try {f(); throw 'missing error';} catch(e) {check(e instanceof ReferenceError);}
      }
      function prior(a=3,b=a){return b;}
      check(prior()===3);
      function bodyLexical(cb=function(){return x;}) {let x=30; return cb();}
      check(bodyLexical()===10);
      function bodyVar(cb=function(){return y;}) {var y=30; return cb();}
      check(bodyVar()===20);
      function sameVar(a=x) {var x=30; return a;}
      check(sameVar()===10);
      function copy(a=7){var a; return a;}
      check(copy()===7 && copy(9)===9);
      function bodyFunction(a=x){function read(){return z;} let z=4; return read();}
      check(bodyFunction()===4);
      function capturedArgs(cb=arguments.length) {let arguments=99; return cb;}
      check(capturedArgs()===0 && capturedArgs(undefined)===1);
      function copiedArgs(a=arguments.length){var arguments; return arguments.length;}
      check(copiedArgs()===0 && copiedArgs(1,2)===2);
      function directArguments(a=arguments){let arguments=99; return a.length;}
      check(directArguments()===0 && directArguments(undefined)===1);
      var getterCalls=0;
      Object.defineProperty(globalThis,'externalDefault',{configurable:true,get:function(){getterCalls++;return 6;}});
      function fromGetter(a=externalDefault){return a;}
      check(fromGetter()===6 && getterCalls===1);
      {
        var outerRead=function(a=outer){return a;}, blocked=false;
        try {outerRead();} catch(e) {blocked=e instanceof ReferenceError;}
        let outer=8;
        check(blocked && outerRead()===8);
      }
      function closureEarly(a=(function(){return b;})(),b=1){return a;}
      try {closureEarly(); throw 'missing error';} catch(e) {check(e instanceof ReferenceError);}
      print('parameter tdz ok');
    "#, "parameter tdz ok\n");
}

#[test]
fn direct_eval_in_a_default_is_rejected_in_both_binding_modes() {
    let source = "function viaEval(a=eval('a')) {return a;} viaEval();";
    for optimize_bindings in [false, true] {
        let options = JavascriptOptions { optimize_bindings, ..Default::default() };
        let error = match compile_javascript_with_options(source, options) {
            Ok(_) => panic!("direct eval unexpectedly compiled"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("eval"), "{error:#}");
    }
}

#[test]
fn async_function_parameter_and_body_lexicals_survive_suspension() {
    run_both(r#"
      function check(ok){if(!ok) throw new Error('async function tdz');}
      var x=11;
      async function read(callback=function(){return x;}) {
        var before=false;
        try { x; } catch(e) { before=e instanceof ReferenceError; }
        await 0;
        let x=22;
        check(before && x===22);
        return callback();
      }
      read().then(function(value){check(value===11); print('async function tdz ok');});
    "#, "async function tdz ok\n");
}
