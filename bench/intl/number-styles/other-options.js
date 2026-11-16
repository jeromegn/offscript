function log(value) { print(JSON.stringify(value)); }
function probe(name, locale, options, value) {
  try {
    const f = new Intl[name](locale, options);
    let result;
    if (name === 'DateTimeFormat') result = [f.format(1577973845123),f.formatRange(1577973845123,1578060245123)];
    if (name === 'PluralRules') result = [0,1,2,3,5,11,21,1.5].map(n => f.select(n));
    if (name === 'RelativeTimeFormat') result = [-2,-1,0,1,2].map(n => f.format(n, value || 'day'));
    if (name === 'ListFormat') result = f.format(['A','B','C']);
    if (name === 'Collator') result = [f.compare('a','A'),f.compare('2','10'),f.compare('ä','z')];
    if (name === 'Segmenter') result = Array.from(f.segment('Hello, world! 日本語')).map(x => [x.segment,x.index,x.isWordLike]);
    if (name === 'DisplayNames') result = f.of(value);
    if (name === 'DurationFormat') result = f.format({hours:1,minutes:2,seconds:3,milliseconds:4});
    log([name, locale, options, f.resolvedOptions(),result]);
  } catch(e) {log([name,locale,options,e.name]);}
}
for(const locale of ['en-US','fr','ar-EG','ja']) {
  for(const dateStyle of ['full','long','medium','short']) probe('DateTimeFormat',locale,{dateStyle,timeStyle:dateStyle,timeZone:'UTC'});
  for(const calendar of ['gregory','buddhist','japanese','hebrew','islamic','chinese','iso8601','foobar']) probe('DateTimeFormat',locale,{calendar,year:'numeric',month:'long',day:'numeric',timeZone:'UTC'});
  for(const hourCycle of ['h11','h12','h23','h24']) probe('DateTimeFormat',locale,{hourCycle,hour:'numeric',minute:'2-digit',second:'2-digit',fractionalSecondDigits:3,timeZone:'UTC'});
  for(const timeZoneName of ['short','long','shortOffset','longOffset','shortGeneric','longGeneric']) probe('DateTimeFormat',locale,{timeZoneName,timeZone:'America/New_York'});
  for(const options of [{dayPeriod:'long'},{weekday:'long'},{month:'narrow',year:'2-digit'},{dateStyle:'full',year:'numeric'},{hour12:false,hourCycle:'h12',hour:'numeric'},{formatMatcher:'basic',minute:'numeric'},{numberingSystem:'thai',year:'numeric'}]) probe('DateTimeFormat',locale,options);
  for(const type of ['cardinal','ordinal']) for(const options of [{},{minimumFractionDigits:2},{maximumSignificantDigits:2},{roundingMode:'ceil',maximumFractionDigits:0},{roundingPriority:'morePrecision',maximumFractionDigits:2,maximumSignificantDigits:2}]) probe('PluralRules',locale,Object.assign({type},options));
  for(const style of ['long','short','narrow']) for(const numeric of ['always','auto']) probe('RelativeTimeFormat',locale,{style,numeric,numberingSystem:'latn'});
  for(const type of ['conjunction','disjunction','unit']) for(const style of ['long','short','narrow']) probe('ListFormat',locale,{type,style});
  for(const options of [{},{usage:'search'},{sensitivity:'base'},{sensitivity:'accent'},{sensitivity:'case'},{ignorePunctuation:true},{numeric:true},{caseFirst:'upper'},{caseFirst:'lower'},{collation:'emoji'},{collation:'phonebk'}]) probe('Collator',locale,options);
  for(const granularity of ['grapheme','word','sentence']) probe('Segmenter',locale,{granularity});
  for(const type of ['language','region','script','currency','calendar','dateTimeField']) for(const style of ['long','short','narrow']) probe('DisplayNames',locale,{type,style,fallback:'code',languageDisplay:'dialect'}, {language:'en-US',region:'US',script:'Latn',currency:'USD',calendar:'gregory',dateTimeField:'day'}[type]);
  for(const style of ['long','short','narrow','digital']) probe('DurationFormat',locale,{style});
}
for(const options of [{},{calendar:'buddhist'},{collation:'phonebk'},{hourCycle:'h23'},{caseFirst:'upper'},{numeric:true},{numberingSystem:'thai'},{language:'fr',script:'Latn',region:'CA'}]) {
 try {const x=new Intl.Locale('en-US',options);log(['Locale',options,x.toString(),x.maximize().toString(),x.minimize().toString(),x.baseName,x.calendar,x.collation,x.hourCycle,x.caseFirst,x.numeric,x.numberingSystem,x.getCalendars(),x.getHourCycles(),x.getNumberingSystems(),x.getTextInfo(),x.getWeekInfo()]);}
 catch(e){log(['Locale',options,e.name]);}
}
for(const key of ['calendar','collation','currency','numberingSystem','timeZone','unit','invalid']) {
 try {const x=Intl.supportedValuesOf(key);log(['supportedValuesOf',key,x.length,x.slice(0,5),x.slice(-5)]);}
 catch(e) {log(['supportedValuesOf',key,e.name]);}
}
