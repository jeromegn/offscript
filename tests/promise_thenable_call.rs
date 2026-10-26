use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn thenable_job_does_not_read_or_invoke_function_prototype_call() {
    let source = r#"
      var trace='', reads=0, calls=0, thenable={};
      function then(resolve, reject) {
        if (this !== thenable) throw new Error('wrong then receiver');
        calls++; trace += 't'; resolve(21); reject('ignored'); throw 'ignored';
      }
      Object.defineProperty(then, 'call', {get:function(){reads++; throw 'poisoned own call';}});
      Object.defineProperty(thenable, 'then', {get:function(){trace += 'g'; return then;}});
      var promise=Promise.resolve(thenable);
      var proto=Object.getPrototypeOf(function(){}), original=proto.call;
      proto.call=function(){throw 'poisoned prototype call';};
      promise.then(function(value){
        proto.call=original;
        if (value!==21 || trace!=='gt' || reads!==0 || calls!==1) throw new Error('thenable job');
        print('thenable call ok');
      }, function(error){proto.call=original; throw error;});
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "thenable call ok\n"
    );
}
