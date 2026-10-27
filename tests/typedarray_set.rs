use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn typedarray_set_handles_arraylikes_cross_types_overlap_and_bigints() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('TypedArray.set '+step);}
      function throws(fn,C){try{fn();}catch(e){return e instanceof C;}return false;}
      var target=new Uint8Array([0,0,0,0]);
      check(target.set([10,20],1)===undefined && target[0]===0 && target[1]===10 && target[2]===20 && target[3]===0);
      target.set({0:31,1:32,length:2},1.9); check(target[1]===31 && target[2]===32);
      var subBuffer=new ArrayBuffer(6), subBytes=new Uint8Array(subBuffer), subview=new Uint8Array(subBuffer,2,3);
      subview.set([44],1); check(subBytes[2]===0 && subBytes[3]===44 && subBytes[4]===0);
      check(Uint8Array.prototype.set.name==='set' && Uint8Array.prototype.set.length===1);
      var order='', offset={valueOf:function(){order+='o';return 1.8;}}, arraylike={get length(){order+='l';return 1;},get 0(){order+='v';return 99;}};
      target.set(arraylike,offset); check(order==='olv' && target[1]===99);
      order=''; check(throws(function(){target.set({get length(){order+='l';return 0;}},Infinity);},RangeError) && order==='l');
      order=''; check(throws(function(){target.set({get length(){order+='l';return 0;}},{valueOf:function(){order+='o';return -1;}});},RangeError) && order==='o');
      order=''; check(throws(function(){Object.getPrototypeOf(Uint8Array.prototype).set.call({}, {valueOf:function(){order+='o';return 0;}},0);},TypeError) && order==='');
      check(throws(function(){target.set([1,2,3],2);},RangeError));
      var reads=0, oversized={length:5,get 0(){reads++;return 1;}};
      check(throws(function(){target.set(oversized);},RangeError) && reads===0);
      check(throws(function(){target.set(null);},TypeError));

      var overlapBuffer=new ArrayBuffer(8), overlap=new Uint8Array(overlapBuffer);
      overlap.set([1,2,3,4,5,6]); overlap.set(new Uint8Array(overlapBuffer,0,5),1);
      check(overlap[0]===1 && overlap[1]===1 && overlap[2]===2 && overlap[3]===3 && overlap[4]===4 && overlap[5]===5);
      overlap.set([1,2,3,4,5,6]); overlap.set(new Uint8Array(overlapBuffer,1,5),0);
      check(overlap[0]===2 && overlap[1]===3 && overlap[2]===4 && overlap[3]===5 && overlap[4]===6 && overlap[5]===6);
      var crossBuffer=new ArrayBuffer(8), crossBytes=new Uint8Array(crossBuffer);
      crossBytes.set([1,2,3,4,5,6]);
      var crossTarget=new Uint8Array(crossBuffer), crossSource=new Uint16Array(crossBuffer,0,3);
      crossTarget.set(crossSource,1);
      check(crossBytes[0]===1 && crossBytes[1]===1 && crossBytes[2]===3 && crossBytes[3]===5 && crossBytes[4]===5 && crossBytes[5]===6);
      var words=new Uint16Array([0x1234,0xabcd]); var narrow=new Uint8Array(2);
      narrow.set(words); check(narrow[0]===0x34 && narrow[1]===0xcd);
      var floats=new Float64Array([1,-0,NaN]); var floatCopy=new Float64Array(3);
      floatCopy.set(floats); check(floatCopy[0]===1 && 1/floatCopy[1]===-Infinity && floatCopy[2]!==floatCopy[2]);
      var nanBuffer=new ArrayBuffer(8), nanView=new DataView(nanBuffer);
      nanView.setBigUint64(0,0x7ff8123456789abcn,true);
      var rawNaN=new Float64Array(nanBuffer), rawNaNCopy=new Float64Array(1); rawNaNCopy.set(rawNaN);
      check(new DataView(rawNaNCopy.buffer).getBigUint64(0,true)===0x7ff8123456789abcn);

      var big=new BigInt64Array([1n,-1n]), unsigned=new BigUint64Array(2);
      unsigned.set(big); check(unsigned[0]===1n && unsigned[1]===18446744073709551615n);
      var signed=new BigInt64Array(2); signed.set(unsigned); check(signed[0]===1n && signed[1]===-1n);
      check(throws(function(){new Uint8Array(2).set(big);},TypeError));
      check(throws(function(){new BigInt64Array(2).set(new Uint8Array([1]));},TypeError));
      check(throws(function(){new Uint8Array(0).set(new BigUint64Array([1n]));},RangeError));
      check(throws(function(){new BigInt64Array(2).set([1]);},TypeError));
      var bigCoercions=0, badBig={valueOf:function(){bigCoercions++;return 1n;}};
      new BigInt64Array(1).set([badBig]); check(bigCoercions===1);

      var resizedBuffer=new ArrayBuffer(8,{maxByteLength:12}), fixed=new Uint8Array(resizedBuffer,0,4);
      new Uint8Array(resizedBuffer)[0]=3;
      var resizeSource={length:2,get 0(){resizedBuffer.resize(2);return {valueOf:function(){return 7;}};},get 1(){return {valueOf:function(){return 8;}};}};
      fixed.set(resizeSource); check(fixed.length===0 && resizedBuffer.byteLength===2 && fixed[0]===undefined);
      resizedBuffer.resize(8); check(fixed.length===4 && fixed[0]===3 && fixed[1]===0);
      var oobBuffer=new ArrayBuffer(8,{maxByteLength:16}), oob=new Uint8Array(oobBuffer,0,8);
      oobBuffer.resize(4); order='';
      check(throws(function(){oob.set([],{valueOf:function(){order+='o';return 0;}});},TypeError) && order==='o');
      check(throws(function(){new Uint8Array(8).set(oob);},TypeError));
      print('TypedArray.set ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        ).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "TypedArray.set ok\n");
    }
}
