function emit(x){print(JSON.stringify(x));}
Object.defineProperty(Intl,'Locale',{writable:false});let d=Object.getOwnPropertyDescriptor(Intl,'Locale');emit([d.writable,d.configurable,new d.value('de').toString()]);
const child=Object.create(Intl);child.supportedValuesOf=3;emit([child.supportedValuesOf,typeof Intl.supportedValuesOf,Object.hasOwn(child,'supportedValuesOf')]);
Object.defineProperty(Intl,'DisplayNames',{enumerable:true});d=Object.getOwnPropertyDescriptor(Intl,'DisplayNames');emit([d.enumerable,d.writable,d.configurable,new d.value('en',{type:'region'}).of('US')]);
emit(Reflect.defineProperty(Intl,'Segmenter',{value:23}));emit(Intl.Segmenter);
for(const C of [Intl.Locale,Intl.DisplayNames,Intl.DurationFormat]){emit([C.name,C.length,String(C)]);for(const name of Object.getOwnPropertyNames(C.prototype).sort()){if(name==='constructor'||name==='variants'||name==='toString')continue;const d=Object.getOwnPropertyDescriptor(C.prototype,name);if(typeof d.value==='function')emit([C.name,name,d.value.length,String(d.value)]);}}
