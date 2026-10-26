use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_length_coercion_validation_and_writable_descriptor() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('array length '+step);}
      function throws(f,ctor){try{f();}catch(e){return e instanceof ctor;}return false;}
      var invalid=[-1,1.5,NaN,Infinity,-Infinity,4294967296,4294967297];
      for(var i=0;i<invalid.length;i++){
        var n=invalid[i];
        check(throws(function(){Array(n);},RangeError));
        var a=[1,2];
        check(throws(function(){a.length=n;},RangeError));
        check(a.length===2 && a[0]===1 && a[1]===2);
      }
      check(Array(-0).length===0 && Array('2')[0]==='2');
      var count=0, a=[1,2,3];
      var v={valueOf:function(){count++;return 2;}};
      a.length=v; check(count===2 && a.length===2);
      var changing={valueOf:function(){count++;return count===1?1:2;}};
      count=0; check(throws(function(){a.length=changing;},RangeError));
      check(count===2 && a.length===2);
      Object.defineProperty(a,'length',{value:1,writable:false});
      var d=Object.getOwnPropertyDescriptor(a,'length');
      check(a.length===1 && !d.writable && !d.configurable && !d.enumerable);
      a.length=0; check(a.length===1);
      check(throws(function(){'use strict';a.length=0;},TypeError));
      a[0]=9; check(a[0]===9);
      a[1]=3; check(a.length===1 && a[1]===undefined);
      check(throws(function(){'use strict';a[1]=3;},TypeError));
      check(throws(function(){Object.defineProperty(a,'1',{value:2});},TypeError));
      Object.defineProperty(a,'01',{value:2}); check(Object.getOwnPropertyDescriptor(a,'01').value===2);
      check(throws(function(){Object.defineProperty(a,'4294967294',{value:2});},TypeError));
      Object.defineProperty(a,'4294967295',{value:4});
      check(Object.getOwnPropertyDescriptor(a,'4294967295').value===4);
      check(throws(function(){Object.defineProperty(a,'length',{writable:true});},TypeError));
      Object.defineProperty(a,'length',{value:1});
      var b=[1,2], calls=0;
      var changingWritable={valueOf:function(){calls++; if(calls===1) Object.defineProperty(b,'length',{writable:false});return 1;}};
      check(throws(function(){'use strict';b.length=changingWritable;},TypeError));
      check(calls===2 && b.length===2);
      count=0;
      var invalidDescriptor={valueOf:function(){count++;return -1;}};
      check(throws(function(){Object.defineProperty([], 'length',{value:invalidDescriptor,configurable:true});},RangeError));
      check(count===2);
      var c=[0,1,2,3];
      Object.defineProperty(c,'2',{value:2,configurable:false});
      Object.defineProperty(c,'3',{value:3,configurable:true});
      check(throws(function(){Object.defineProperty(c,'length',{value:1,writable:false});},TypeError));
      check(c.length===3 && !Object.getOwnPropertyDescriptor(c,'length').writable);
      check(Object.getOwnPropertyDescriptor(c,'2').value===2);
      check(Object.getOwnPropertyDescriptor(c,'3')===undefined);
      var silent=[0,1,2];
      Object.defineProperty(silent,'1',{value:1,configurable:false});
      silent.length=0;
      check(silent.length===2 && silent[2]===undefined);
      check(throws(function(){'use strict';silent.length=0;},TypeError));
      check(silent.length===2);
      print('array length descriptor ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "array length descriptor ok\n");
}

#[test]
fn array_negative_length_throws_range_error() {
    let source = r#"try { Array(-1); print('no error'); } catch(e) { print(e.name); print(e instanceof RangeError); }"#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "RangeError\ntrue\n");
}
