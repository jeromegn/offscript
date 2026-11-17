function emit(x){print(JSON.stringify(x));}
for(const tag of ['en-u-rg-gbzzzz','en-US-u-rg-zzzzzz','en-GB-u-rg-uszzzz','en-u-rg-sazzzz','en-u-rg-mmzzzz']){const l=new Intl.Locale(tag),w=l.getWeekInfo();emit([tag,l.getCalendars(),l.getHourCycles(),[w.firstDay,w.weekend]]);}
for(const tag of ['en-u-sd-gbeng','en-u-sd-iren','en-US-u-sd-gbeng']){const l=new Intl.Locale(tag),w=l.getWeekInfo();emit([tag,l.getCalendars(),[w.firstDay,w.weekend]]);}
for(const tag of ['und','abcde','abcde-US']){const l=new Intl.Locale(tag);emit([tag,l.maximize().toString(),l.minimize().toString(),l.getCalendars(),l.getHourCycles(),l.getNumberingSystems()]);}
const variant=new Intl.Locale('sl-rozaj-biske');emit('variants' in Intl.Locale.prototype?variant.variants:variant.toString().slice(3));
