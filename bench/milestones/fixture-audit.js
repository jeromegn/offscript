// Unmeasured audit only. Own enumerable values, arrays, function arity/prototype
// graphs and cross-global identities; not an exhaustive language/host proof.
(function(){
  var all=[],values=[],aliases=[];
  for(var i=0;i<__ms_fixture_names.length;i++)values.push(globalThis[__ms_fixture_names[i]]);
  function graph(root){
    var seen=[];
    function walk(v){
      if(v===globalThis)return ['global'];
      if(v===null)return ['null'];
      var t=typeof v;
      if(t!=='object'&&t!=='function')return t==='undefined'?['undefined']:[t,v];
      var prior=seen.indexOf(v);if(prior>=0)return ['ref',prior];
      var id=seen.length;if(id>4000)throw new Error('fixture graph bound');seen.push(v);
      var keys=Object.keys(v).sort(),fields=[];
      for(var j=0;j<keys.length;j++)fields.push([keys[j],walk(v[keys[j]])]);
      return [t,id,Array.isArray(v)?v.length:null,t==='function'?v.length:null,fields,
        t==='function'&&Object.prototype.hasOwnProperty.call(v,'prototype')?walk(v.prototype):null];
    }
    return walk(root);
  }
  for(var a=0;a<values.length;a++){
    all.push([__ms_fixture_names[a],graph(values[a])]);
    for(var b=0;b<a;b++)if(values[a]!==null&&(typeof values[a]==='object'||typeof values[a]==='function')&&values[a]===values[b])
      aliases.push([__ms_fixture_names[b],__ms_fixture_names[a]]);
  }
  print('FIXTURE_AUDIT '+JSON.stringify({schema:3,globals:all,aliases:aliases}));
})();
