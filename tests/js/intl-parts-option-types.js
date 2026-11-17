function emit(x){print(JSON.stringify(x));}
for(const name of ['Segmenter','DurationFormat','DisplayNames'])for(const options of [undefined,null,3,true,'text',Symbol('x'),1n]){try{const f=new Intl[name]('en',options);emit([name,String(options),f.resolvedOptions().style||f.resolvedOptions().granularity]);}catch(e){emit([name,String(options),e.name]);}}
let reads=[];
for(const key of ['type','style','granularity','localeMatcher'])Object.defineProperty(Number.prototype,key,{configurable:true,get(){reads.push(key);return key==='type'?'region':undefined;}});
for(const name of ['Segmenter','DurationFormat','DisplayNames']){try{new Intl[name]('en',3);emit('constructed');}catch(e){emit([name,e.name,reads]);}}
emit(Intl.Segmenter.supportedLocalesOf('en',3));emit(Intl.DurationFormat.supportedLocalesOf('en',3));emit(Intl.DisplayNames.supportedLocalesOf('en',3));

const l=new Intl.Locale('en-US');const a=l.getCalendars(),b=l.getCollations(),w=l.getWeekInfo(),z=l.getTimeZones();a[0]='changed';b.length=0;w.firstDay=0;w.weekend.length=0;z.length=0;emit([l.getCalendars()[0],l.getCollations().length>0,l.getWeekInfo().firstDay,l.getWeekInfo().weekend,l.getTimeZones().length>0]);
