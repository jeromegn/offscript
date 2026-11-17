function emit(v) { print(JSON.stringify(v)); }
for(const tag of ['en-US','fr-CA','de-DE','ru','ar-EG','ja-JP','hi-IN','zh-Hant-TW','sr-Latn-RS','en-GB-u-ca-buddhist-nu-thai-hc-h23','de-1901','iw-IL']) {
 for(const options of [undefined,{calendar:'buddhist',collation:'phonebk',hourCycle:'h23',caseFirst:'upper',numeric:true,numberingSystem:'thai'},{language:'fr',script:'Latn',region:'CA'},{firstDayOfWeek:'3'},{numeric:false}]) {
  try {
   const l=new Intl.Locale(tag,options),w=l.getWeekInfo();
   emit([tag,options,l.toString(),l.baseName,l.language,l.script,l.region,l.calendar,l.collation,l.firstDayOfWeek,l.hourCycle,l.caseFirst,l.numeric,l.numberingSystem,l.maximize().toString(),l.minimize().toString(),l.getCalendars(),l.getCollations(),l.getHourCycles(),l.getNumberingSystems(),l.getTextInfo(),[w.firstDay,w.weekend]]);
  }catch(e){emit([tag,options,e.name]);}
 }
}
for(const tag of ['en','de-DE','ja-JP','xx-ZZ']) {const l=new Intl.Locale(tag);emit([tag,l.getTimeZones()]);}
const locale=new Intl.Locale('fr-CA-u-nu-latn');locale.toString=()=>{throw new Error('must use Locale internal tag');};
emit(Intl.getCanonicalLocales(locale));emit(Intl.getCanonicalLocales([locale,'de',locale]));
for(const C of ['NumberFormat','DateTimeFormat','PluralRules','Collator','ListFormat','RelativeTimeFormat']) emit([C,Intl[C].supportedLocalesOf([locale,'de']),new Intl[C](locale).resolvedOptions().locale.startsWith('fr')]);
for(const tag of [undefined,null,3,true,Symbol('x'),'','abcd','en_US','en-u-ca-gregory-u-nu-latn','de-1901-1901','x-private']) {
 try{new Intl.Locale(tag);emit('no error');}catch(e){emit([String(tag),e.name]);}
}
for(const options of [null,{language:'abcd'},{language:'e'},{script:'latin'},{region:'1234'},{calendar:'x'},{collation:'x'},{hourCycle:'H12'},{caseFirst:'UPPER'},{numberingSystem:'x'},{firstDayOfWeek:'8'}]) {
 try{new Intl.Locale('en',options);emit('no error');}catch(e){emit([options,e.name]);}
}
const p=Intl.Locale.prototype;
for(const name of ['toString','maximize','minimize','getCalendars','getCollations','getHourCycles','getNumberingSystems','getTimeZones','getTextInfo','getWeekInfo']) {
 try{p[name].call({});emit('no error');}catch(e){emit([name,e.name]);}
}
const a=new Intl.Locale('en-US');const c=a.getCalendars();c[0]='mutated';emit([a.getCalendars(),a.getCalendars()===a.getCalendars()]);
class Sub extends Intl.Locale {} const sub=new Sub('de');emit([sub instanceof Sub,sub instanceof Intl.Locale,sub.toString()]);
emit([Intl.Locale.length,Intl.Locale.name,String(Intl.Locale),String(p.toString),Object.getOwnPropertyDescriptor(Intl,'Locale').writable,Object.getOwnPropertyDescriptor(Intl,'Locale').enumerable]);

const unknown=new Intl.Locale('en',{calendar:'foo',collation:'foobar',numberingSystem:'foobar'});emit([unknown.toString(),unknown.calendar,unknown.collation,unknown.numberingSystem]);

for(const key of ['calendar','collation','numberingSystem','firstDayOfWeek']){const l=new Intl.Locale('en',{[key]:'true'});emit([key,l.toString(),l[key]]);}
