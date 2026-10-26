use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn arraybuffer_and_dataview_share_guest_owned_bytes() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('binary storage'); }
      function throws(f, C) { try { f(); } catch (e) { return e instanceof C; } return false; }
      var b=new ArrayBuffer(4,{maxByteLength:8});
      var a=new DataView(b), view=new DataView(b,1,2);
      check(b.byteLength===4 && b.maxByteLength===8 && b.resizable);
      check(a.buffer===b && a.byteOffset===0 && a.byteLength===4 && ArrayBuffer.isView(a));
      check(!ArrayBuffer.isView(b));
      a.setUint8(1,255); check(view.getUint8(0)===255 && view.getInt8(0)===-1);
      view.setInt8(1,-2); check(a.getUint8(2)===254);
      b.resize(7); check(a.byteLength===7 && view.byteLength===2 && a.getUint8(6)===0);
      b.resize(1); check(a.byteLength===1 && throws(function(){return view.byteLength;},TypeError));
      b.resize(4); check(view.byteLength===2 && a.getUint8(1)===0);
      check(throws(function(){b.resize(9);},RangeError));
      check(throws(function(){new ArrayBuffer(-1);},RangeError));
      check(throws(function(){ArrayBuffer(2);},TypeError));
      check(throws(function(){new DataView(b,5);},RangeError));
      check(throws(function(){a.getUint8(4);},RangeError));
      var index={valueOf:function(){b.resize(1); return 2;}};
      check(throws(function(){a.getUint8(index);},RangeError));
      b.resize(4);
      var value={valueOf:function(){b.resize(1); return 7;}};
      check(throws(function(){a.setUint8(2,value);},RangeError));
      b.resize(4);
      check(throws(function(){DataView.prototype.getUint8.call({},0);},TypeError));
      var getter=Object.getOwnPropertyDescriptor(ArrayBuffer.prototype,'byteLength').get;
      check(getter.call(b)===4 && throws(function(){getter.call({});},TypeError));
      check(Object.prototype.toString.call(b)==='[object ArrayBuffer]');
      check(Object.prototype.valueOf.call(b)===b);
      check(throws(function(){String.prototype.valueOf.call(b);},TypeError));
      check(throws(function(){String.prototype.toString.call(a);},TypeError));
      check(String.prototype.valueOf.call(new String('x'))==='x');
      b.extra=7; var {byteLength,...rest}=b;
      check(byteLength===4 && rest.extra===7);
      check(throws(function(){getter.call(rest);},TypeError));
      check(Object.getPrototypeOf(rest)===Object.prototype);
      var inherited=Object.create(b), copied={};
      Object.defineProperty(copied,'extra',Object.getOwnPropertyDescriptor(b,'extra'));
      check(copied.extra===7 && throws(function(){getter.call(copied);},TypeError));
      check(throws(function(){getter.call(inherited);},TypeError));
      check(throws(function(){DataView.prototype.getUint8.call(Object.create(a),0);},TypeError));
      var {...viewRest}=a;
      check(throws(function(){DataView.prototype.getUint8.call(viewRest,0);},TypeError));
      print('arraybuffer dataview ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "arraybuffer dataview ok\n");
}
