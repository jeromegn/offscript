function emit(x){print(JSON.stringify(x));}
for(const key of ['calendar','collation','currency','numberingSystem','timeZone','unit']) {
 const a=Intl.supportedValuesOf(key),b=Intl.supportedValuesOf(key);let sorted=true;
 for(let i=1;i<a.length;i++)if(a[i-1]>=a[i])sorted=false;
 emit([key,sorted,a!==b,a.every(x=>typeof x==='string')]);a[0]='changed';emit(Intl.supportedValuesOf(key)[0]!=='changed');
}
for(const [key,items] of [['calendar',['gregory','iso8601','hebrew','buddhist','islamic-civil']],['collation',['emoji','eor','phonebk','pinyin']],['currency',['USD','JPY','KWD','EUR','INR']],['numberingSystem',['latn','arab','thai','hanidec']],['timeZone',['Europe/Paris','America/New_York','Asia/Tokyo']],['unit',['byte','celsius','kilometer','percent','year']]]) {
 const a=Intl.supportedValuesOf(key);emit([key,items.map(x=>a.includes(x))]);
 for(const x of items){let f;if(key==='calendar')f=new Intl.DateTimeFormat('en',{calendar:x,timeZone:'UTC'});if(key==='collation')f=new Intl.Collator('de',{collation:x});if(key==='currency')f=new Intl.NumberFormat('en',{style:'currency',currency:x});if(key==='numberingSystem')f=new Intl.NumberFormat('en',{numberingSystem:x});if(key==='timeZone')f=new Intl.DateTimeFormat('en',{timeZone:x});if(key==='unit')f=new Intl.NumberFormat('en',{style:'unit',unit:x});emit([key,x,typeof f.resolvedOptions()==='object']);}
}
emit(Intl.supportedValuesOf('unit'));
for(const key of [undefined,null,'','invalid','Calendar',Symbol('x')]){try{Intl.supportedValuesOf(key);emit('no error');}catch(e){emit([String(key),e.name]);}}
emit([Intl.supportedValuesOf.length,Intl.supportedValuesOf.name,String(Intl.supportedValuesOf)]);
try{new Intl.supportedValuesOf('unit');emit('constructable');}catch(e){emit(e.name);}
emit(Intl.supportedValuesOf({toString(){return 'unit';}}).length);
