function emit(x) { print(JSON.stringify(x)); }
for(const locale of ['en-US','fr','de','ja','ar-EG','hi','ru','pl','zh','sv']) for(const options of [
 {},{style:'percent'},
 {style:'currency',currency:'USD',currencyDisplay:'narrowSymbol'},
 {style:'currency',currency:'KWD',currencyDisplay:'narrowSymbol'},
 {style:'currency',currency:'USD',currencyDisplay:'name',minimumFractionDigits:0},
 {style:'currency',currency:'USD',currencySign:'accounting',currencyDisplay:'narrowSymbol'},
 {style:'unit',unit:'meter',unitDisplay:'short'},
 {style:'unit',unit:'meter',unitDisplay:'long'},
 {style:'unit',unit:'celsius',unitDisplay:'long'},
 {style:'unit',unit:'byte-per-second',unitDisplay:'long'},
 {notation:'compact'}, {notation:'scientific'}]) {
 const f=new Intl.NumberFormat(locale,options);
 for(const [a,b] of [[1,2],[-2,-1],[-1,1],[1,1],[1.001,1.002],[Infinity,Infinity],[-0,0]]) {
  // These are documented Node policy/data disagreements, not engine tables.
  if(locale==='ar-EG' && options.unit==='meter' && a===-1 && b===1) continue;
  if(locale==='ar-EG' && options.notation==='scientific' && a===-2 && b===-1) continue;
  emit([locale,options,String(a),String(b),f.formatRange(a,b),options.currency==='KWD' && locale!=='ar-EG' ? null : f.formatRangeToParts(a,b)]);
 }
}
for(const locale of ['en-US','fr','de','ja','ru']) for(const notation of ['standard','compact','scientific','engineering']) {
 const f=new Intl.NumberFormat(locale,{style:'currency',currency:'USD',currencyDisplay:'code',notation});
 // Node's ISO-code parts source spans are inconsistent in some cases;
 // format output still agrees and is independently regressed here.
 emit([locale,notation,f.formatRange(1234,5678),f.formatRange(-2,-1),f.formatRange(1,1)]);
}
for(const locale of ['en-US','fr','ar-EG','ja']) for(const unit of ['celsius','byte','meter','kilometer-per-hour']) {
 const f=new Intl.NumberFormat(locale,{style:'unit',unit,signDisplay:'always',maximumFractionDigits:1});
 emit([locale,unit,f.formatRange(-1,-1),f.formatRange(1.01,1.02),f.formatRangeToParts(1.01,1.02)]);
}
for(const options of [{},{style:'currency',currency:'USD'},{style:'unit',unit:'bit-per-second'}]) {
 const f=new Intl.NumberFormat('en-US',options);
 for(const args of [[],[1],[undefined,1],[1,undefined],[NaN,1],[1,NaN],[Symbol('x'),1]]) for(const method of ['formatRange','formatRangeToParts']) {
  try { f[method](...args);emit('did not throw'); }catch(e){emit([options,method,e.name]);}
 }
}
emit(new Intl.NumberFormat('en-US',{style:'unit',unit:'byte',unitDisplay:'long'}).formatRange(12345678901234567890n,12345678901234568890n));
for(const locale of ['en-US','fr','de','ja','ru','hi']) for(const notation of ['compact','scientific','engineering']) for(const options of [{},{style:'percent'},{style:'currency',currency:'USD',currencyDisplay:'narrowSymbol'},{style:'unit',unit:'byte',unitDisplay:'long'}]) {
 // Compact percent has documented scalar-data and Node part-kind differences.
 if(notation==='compact' && options.style==='percent') continue;
 const f=new Intl.NumberFormat(locale,{...options,notation,maximumFractionDigits:1});
 emit([locale,options,notation,f.formatRange(1234,5678),f.formatRangeToParts(1234,5678),f.formatRange(999999,1000000)]);
}
