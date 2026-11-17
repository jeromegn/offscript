'use strict';
function emit(x){print(JSON.stringify(x));}
Object.freeze(Intl);emit(Object.isFrozen(Intl));
for(const name of ['Locale','supportedValuesOf','DisplayNames','Segmenter','DurationFormat']){const d=Object.getOwnPropertyDescriptor(Intl,name);emit([name,typeof d.value,d.get,d.set,d.writable,d.enumerable,d.configurable,String(d.value)]);try{Intl[name]=3;emit('writable');}catch(e){emit(e.name);}}
emit(new Intl.Locale('fr').maximize().toString());emit(new Intl.DisplayNames('en',{type:'region'}).of('GB'));emit(Array.from(new Intl.Segmenter('en').segment('ä')).map(x=>x.segment));emit(new Intl.DurationFormat('en',{style:'digital'}).format({seconds:1}));emit(Intl.supportedValuesOf('unit').length);
