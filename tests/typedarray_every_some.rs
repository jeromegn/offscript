use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn typedarray_every_and_some_observe_live_values_and_snapshot_arguments() {
    let source = r#"
      var checks=0; function check(value){checks++;if(!value)throw new Error('TypedArray predicate '+checks);}
      var values=new Uint8Array([4,5,6]), retained=[], calls=0;
      var receiver={seen:0};
      check(values.every(function(value,index,array){
        retained.push(arguments);
        this.seen++;
        calls++;
        if(index===0) array[1]=9;
        if(index===1) check(value===9);
        return array===values;
      },receiver));
      check(receiver.seen===3 && calls===3);
      check(retained.length===3 && retained[0]!==retained[1]);
      check(retained[0][0]===4 && retained[0][1]===0 && retained[0][2]===values);
      check(retained[1][0]===9 && retained[1][1]===1 && retained[1][2]===values);
      check(retained[2][0]===6 && retained[2][1]===2 && retained[2][2]===values);

      var strictThis='unset';
      function strictCallback(){'use strict';strictThis=this;return true;}
      check(values.every(strictCallback) && strictThis===undefined);
      check(values.every(strictCallback,null) && strictThis===null);
      check(values.every(strictCallback,7) && strictThis===7);
      var sloppyThis, boundThis={calls:0};
      function sloppyCallback(){sloppyThis=this;return true;}
      check(values.every(sloppyCallback,null) && sloppyThis===globalThis);
      function boundCallback(){this.calls++;return true;}
      check(values.every(boundCallback.bind(boundThis)) && boundThis.calls===3);

      calls=0;
      check(values.some(function(value,index,array){calls++;return value===9 && index===1 && array===values;}));
      check(calls===2);
      calls=0;
      check(!values.some(function(){calls++;return false;}));
      check(calls===3);
      check(new Uint8Array(0).every(function(){throw new Error('empty every callback');}));
      check(!new Uint8Array(0).some(function(){throw new Error('empty some callback');}));
      check(new BigInt64Array([1n,2n]).every(function(value){return typeof value==='bigint';}));

      var threw=false; try{Uint8Array.prototype.every.call({},function(){})}catch(e){threw=e instanceof TypeError;} check(threw);
      threw=false; try{values.some(1)}catch(e){threw=e instanceof TypeError;} check(threw);
      check(Uint8Array.prototype.every.name==='every' && Uint8Array.prototype.every.length===1);
      check(Uint8Array.prototype.some.name==='some' && Uint8Array.prototype.some.length===1);
      print('TypedArray every/some ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "TypedArray every/some ok\n"
    );
}
