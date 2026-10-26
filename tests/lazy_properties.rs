use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_and_promise_maps_materialize_without_observable_changes() {
    let source = r#"
        function eq(a,b) { if(a!==b) throw new Error('lazy map: '+a+' != '+b); }
        var a=[1,2], b=[3,4], key=Symbol('key');
        var map=new Map(); map.set(a, 'a'); map.set(b, 'b');
        eq(map.get(a),'a'); eq(map.get(b),'b'); eq(Object.keys(a).length,0);
        a.label='first'; a[key]=9;
        eq(b.label,undefined); eq(b[key],undefined); eq(a[key],9);
        eq(Object.getOwnPropertyDescriptor(a,'label').value,'first');
        Object.defineProperty(a,'twice',{get:function(){return this.length*2;},configurable:true});
        eq(a.twice,4); a.length=3; eq(a.twice,6);
        delete a.label; delete a[key]; delete a.twice;
        eq(a.label,undefined); eq(a[key],undefined); eq(map.get(a),'a');
        Array.prototype.lazyInherited=19;
        var fresh=[], seen=false;
        eq(fresh.lazyInherited,19);
        for(var name in fresh) { if(name==='lazyInherited') seen=true; }
        eq(seen,true); eq(Object.keys(fresh).length,0);
        delete Array.prototype.lazyInherited;
        var p=new Promise(function(resolve){resolve(1);});
        var q=new Promise(function(resolve){resolve(2);});
        map.set(p,'p'); map.set(q,'q');
        p.label='promise'; p[key]=11;
        eq(q.label,undefined); eq(q[key],undefined); eq(p[key],11);
        eq(map.get(p),'p'); eq(map.get(q),'q');
        delete p.label; delete p[key]; eq(map.get(p),'p');
        console.log('lazy properties ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "lazy properties ok\n"
    );
}
