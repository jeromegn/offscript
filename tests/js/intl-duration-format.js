function emit(x){print(JSON.stringify(x));}
const durations=[{years:1,months:2,weeks:3,days:4,hours:5,minutes:6,seconds:7,milliseconds:8,microseconds:9,nanoseconds:10},{hours:1,minutes:2,seconds:3,milliseconds:4,microseconds:5,nanoseconds:6},{hours:-1,minutes:-2,seconds:-3,milliseconds:-4},{milliseconds:1},{seconds:0},{hours:0,seconds:5},{minutes:90,seconds:80},{seconds:1234,milliseconds:12345}, {milliseconds:1234,microseconds:5678,nanoseconds:9012}];
for(const locale of ['en','fr','de','ru','ar-EG','hi','ja','fi','bn'])for(const style of ['long','short','narrow','digital']){
 const f=new Intl.DurationFormat(locale,{style});emit([locale,style,f.resolvedOptions()]);
 for(const d of durations)emit([f.format(d),f.formatToParts(d)]);
}
for(const options of [{style:'digital',fractionalDigits:0},{style:'digital',fractionalDigits:3},{style:'digital',fractionalDigits:9},{style:'long',milliseconds:'numeric',fractionalDigits:2},{style:'long',microseconds:'numeric',fractionalDigits:3},{style:'long',nanoseconds:'numeric',fractionalDigits:3},{yearsDisplay:'always',secondsDisplay:'always'},{hours:'long',minutes:'numeric'},{hours:'2-digit',hoursDisplay:'auto',minutesDisplay:'auto',secondsDisplay:'auto'},{style:'digital',numberingSystem:'latn'},{style:'digital',numberingSystem:'thai'},{style:'digital',hoursDisplay:'auto',minutesDisplay:'auto',secondsDisplay:'auto'}]){
 const f=new Intl.DurationFormat('en',options);emit([options,f.resolvedOptions()]);for(const d of durations)emit([f.format(d),f.formatToParts(d)]);
}
for(const options of [null,{style:'wide'},{numberingSystem:'x'},{years:'numeric'},{hours:'wide'},{milliseconds:'2-digit'},{hours:'numeric',minutes:'long'},{milliseconds:'numeric',microseconds:'long'},{milliseconds:'numeric',millisecondsDisplay:'always'},{fractionalDigits:10},{fractionalDigits:NaN},{secondsDisplay:'bad'}]){try{new Intl.DurationFormat('en',options);emit('no error');}catch(e){emit(e.name);}}
const f=new Intl.DurationFormat('en',{style:'long'});
for(const d of [undefined,null,1,'PT1H',{}, {hours:undefined},{hours:1.5},{seconds:Infinity},{hours:1,minutes:-1},{hours:1n},{years:4294967296},{seconds:9007199254740992},{nanoseconds:9.007199254740992e24},{days:104249991375,seconds:28000}]){try{emit(f.format(d));}catch(e){emit(e.name);}}
const seen=[];const input={};for(const key of ['years','months','weeks','days','hours','minutes','seconds','milliseconds','microseconds','nanoseconds'])Object.defineProperty(input,key,{get(){seen.push(key);return 1;}});f.format(input);emit(seen);
for(const name of ['format','formatToParts','resolvedOptions']){try{Intl.DurationFormat.prototype[name].call({});emit('no error');}catch(e){emit(e.name);}}
class Sub extends Intl.DurationFormat{}const sub=new Sub(new Intl.Locale('fr'));emit([sub instanceof Sub,sub.format({hours:1}),Intl.DurationFormat.length,String(Intl.DurationFormat),String(Intl.DurationFormat.prototype.format)]);
emit(Intl.DurationFormat.supportedLocalesOf([new Intl.Locale('fr'),'de','zz']));

const trace=[];const mixed={};for(const key of ['days','hours','microseconds','milliseconds','minutes','months','nanoseconds','seconds','weeks','years'])Object.defineProperty(mixed,key,{get(){trace.push(key);return key==='hours'?1:key==='minutes'?-1:0;}});try{f.format(mixed);}catch(e){emit([e.name,trace]);}
