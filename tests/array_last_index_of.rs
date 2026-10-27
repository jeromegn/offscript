use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn last_index_of_respects_holes_inheritance_and_ordered_conversion() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Array.lastIndexOf'); }
      var a=[10,,30,10];
      check(a.lastIndexOf(10)===3 && a.lastIndexOf(10,2)===0);
      check(a.lastIndexOf(10,-2)===0 && a.lastIndexOf(10,-5)===-1);
      check(a.lastIndexOf(undefined)===-1 && [NaN].lastIndexOf(NaN)===-1);
      var p={}; Object.defineProperty(p,'1',{get:function(){return 17;},configurable:true});
      Object.setPrototypeOf(a,p);
      check(Array.prototype.lastIndexOf.call(a,17)===1);
      var order='', obj={get length(){order+='l';return 3;}, get 2(){order+='g';return 7;}};
      var start={valueOf:function(){order+='i';return 2;}};
      check(Array.prototype.lastIndexOf.call(obj,7,start)===2 && order==='lig');
      order=''; var zero={length:0}; check(Array.prototype.lastIndexOf.call(zero,1,start)===-1 && order==='');
      check(Array.prototype.lastIndexOf.call('abca','a')===3);
      check(new Array('new','zoo','revue').lastIndexOf('zoo')===1);
      var fn=Array.prototype.lastIndexOf, desc=Object.getOwnPropertyDescriptor(Array.prototype,'lastIndexOf');
      check(fn.name==='lastIndexOf' && fn.length===1 && desc.writable && !desc.enumerable && desc.configurable);
      try { new fn(); throw new Error('constructed'); }
      catch(e) { check(e instanceof TypeError); }
      print('Array.lastIndexOf ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Array.lastIndexOf ok\n");
}
