use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn collection_keys_order_live_iteration_and_compaction_match_deno() {
    let source = format!(
        "{}\nconsole.log(JSON.stringify(exerciseCollections()));",
        include_str!("fixtures/collections.js")
    );
    let artifact = compile_javascript(&source).unwrap();
    let output = execute_javascript(&artifact.wasm).unwrap();
    let actual: serde_json::Value = serde_json::from_str(output.trim()).expect(&output);
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/collections.expected.json")).unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn retained_keys_survive_gc_and_repeated_churn_releases_storage() {
    let source = r#"
      var map=new Map(), keys=[];
      for(var i=0;i<400;i++){var key={i:i};keys.push(key);map.set(key,i);}
      for(var round=0;round<20;round++){
        for(var j=0;j<400;j++){if(map.get(keys[j])!==j)throw new Error('identity');map.set('temporary'+j,{value:j});}
        for(var k=0;k<400;k++)map.delete('temporary'+k);
      }
      var state=JAWSM.collectionState(map);
      if(map.size!==400||state.entries.length>map.size*2+32||state.buckets.length>2048)throw new Error('unbounded storage');
      map.clear();if(map.size!==0||state.entries.length!==0||state.buckets.length!==16)throw new Error('clear');
      console.log('ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    let mut config = ferroscript::runtime_config();
    config.gc_heap_initial_size(1024 * 1024);
    let engine = wasmtime::Engine::new(&config).unwrap();
    let module = wasmtime::Module::new(&engine, &artifact.wasm).unwrap();
    assert_eq!(
        ferroscript::execute_javascript_module(&module).unwrap(),
        "ok\n"
    );
}
