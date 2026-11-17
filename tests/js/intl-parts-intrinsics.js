function emit(x){print(JSON.stringify(x));}
Object.defineProperty(String.prototype,Symbol.split,{configurable:true,get(){throw new Error('public @@split must not be read');}});
String.prototype.split=function(){throw new Error('public split must not be called');};
String.prototype.toUpperCase=function(){throw new Error('public upper must not be called');};
const l=new Intl.Locale('EN-us-u-ca-gregory',{numberingSystem:'thai'});emit([l.toString(),l.getCalendars(),l.getNumberingSystems()]);
emit(Intl.getCanonicalLocales(l));emit(Intl.supportedValuesOf('currency').includes('USD'));
emit(new Intl.DisplayNames('en',{type:'language'}).of('sr-Latn-RS'));
emit(Array.from(new Intl.Segmenter('en',{granularity:'word'}).segment('one two')).map(x=>[x.segment,x.isWordLike]));
const d=new Intl.DurationFormat('en',{style:'digital'});emit([d.format({hours:1,seconds:2,milliseconds:3}),d.formatToParts({hours:1,seconds:2,milliseconds:3})]);
