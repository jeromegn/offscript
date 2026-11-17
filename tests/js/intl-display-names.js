function emit(x){print(JSON.stringify(x));}
const values={language:['en','en-US','sr-Latn-RS','zh-Hant','de-1901','zzz-US','abcde-US'],region:['US','GB','419','XX'],script:['Latn','Cyrl','Hans','Qaaa'],currency:['USD','JPY','EUR','ZZZ'],calendar:['gregory','buddhist','japanese','foobar'],dateTimeField:['era','year','quarter','month','weekOfYear','weekday','day','dayPeriod','hour','minute','second','timeZoneName']};
for(const locale of ['en','fr','de','ru','ar','hi','ja','zh-Hant'])for(const type of Object.keys(values))for(const style of ['long','short','narrow'])for(const fallback of ['code','none']) {
 const d=new Intl.DisplayNames(locale,{type,style,fallback});emit([locale,type,style,fallback,d.resolvedOptions(),values[type].map(x=>d.of(x))]);
}
for(const locale of ['en','fr','de','ja'])for(const languageDisplay of ['dialect','standard']){const d=new Intl.DisplayNames(locale,{type:'language',languageDisplay});emit([locale,languageDisplay,['en-US','en-GB','zh-Hant','sr-Latn-RS'].map(x=>d.of(x))]);}
for(const options of [undefined,null,{}, {type:'invalid'}, {type:'language',style:'wide'}, {type:'language',fallback:'bad'}, {type:'language',languageDisplay:'bad'}]){try{new Intl.DisplayNames('en',options);emit('no error');}catch(e){emit(e.name);}}
for(const [type,code] of [['language','en-u-ca-gregory'],['language','abcd'],['language','en_US'],['region','USA'],['region','1A2'],['script','Latin'],['currency','US'],['currency','12A'],['calendar','gregorian'],['dateTimeField','week']]){try{new Intl.DisplayNames('en',{type}).of(code);emit('no error');}catch(e){emit([type,code,e.name]);}}
for(const name of ['of','resolvedOptions']){try{Intl.DisplayNames.prototype[name].call({});emit('no error');}catch(e){emit(e.name);}}
const d=new Intl.DisplayNames(new Intl.Locale('fr'),{type:'region'});emit(d.of({toString(){return 'US';}}));
class Sub extends Intl.DisplayNames {}const sub=new Sub('en',{type:'region'});emit([sub instanceof Sub,sub.of('US'),Intl.DisplayNames.length,String(Intl.DisplayNames),String(Intl.DisplayNames.prototype.of)]);
emit(Intl.DisplayNames.supportedLocalesOf([new Intl.Locale('fr'),'de','zz']));
