function emit(x){print(JSON.stringify(x));}
for(const tag of ['en-t-ABCDE-us','ABCDEF-US-t-ABCDEFG-Latn-DE-h0-hybrid','de-t-abcde-1901-h0-foobar-u-nu-thai-x-t-und','abcde-t-abcde','en-a-foo-t-ABCDEFG-US-h0-hybrid-x-private']){
 try{const l=new Intl.Locale(tag);emit([Intl.getCanonicalLocales(tag),l.toString(),l.baseName,l.maximize().toString(),l.minimize().toString(),l.getCalendars(),l.getHourCycles(),l.getNumberingSystems()]);}catch(e){emit([tag,e.name]);}
}
