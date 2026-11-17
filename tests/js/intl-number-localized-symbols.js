function emit(x) { print(JSON.stringify(x)); }
for (const locale of ['en-US','fr','de','ar-EG','hi','ja','ru','pl']) for (const style of ['decimal','percent','currency','unit']) {
 const base={style};if(style==='currency'){base.currency='USD';base.currencyDisplay='narrowSymbol';}if(style==='unit')base.unit='byte';
 for(const notation of ['standard','scientific','engineering']) for(const signDisplay of ['auto','always']) {
  const f=new Intl.NumberFormat(locale,{...base,notation,signDisplay});
  emit([locale,style,notation,signDisplay,[NaN,Infinity,-Infinity,1234.5,-1234.5].map(x=>f.format(x)),f.formatToParts(NaN),f.formatToParts(-1234.5)]);
 }
}
for(const locale of ['ar-EG-u-nu-latn','ar-EG-u-nu-arab','en-US-u-nu-latn']) {
 const f=new Intl.NumberFormat(locale,{notation:'scientific',signDisplay:'always'});
 emit([locale,f.format(NaN),f.format(-1234.5),f.formatToParts(-1234.5)]);
}
