// Exact output generated with Node 24.16.0. ICU4X/Node data disagreements
// and missing ICU4X unit categories are listed in docs/intl-number-styles.md.
function emit(value) { print(JSON.stringify(value)); }
for (const locale of ['en-US', 'de', 'fr', 'ja', 'ru', 'ar-EG', 'hi']) {
  for (const currency of ['USD', 'JPY', 'KWD']) {
    const f = new Intl.NumberFormat(locale, {style:'currency',currency,currencyDisplay:locale==='fr' && currency==='JPY' ? 'code' : 'symbol'});
    emit([locale,currency,f.format(1),f.format(-1234.567),f.resolvedOptions()]);
  }
  for (const currencyDisplay of ['symbol','narrowSymbol','code','name']) {
    const f = new Intl.NumberFormat(locale,{style:'currency',currency:'CAD',currencyDisplay,currencySign:'accounting'});
    emit([locale,currencyDisplay,[-1,0,1,2,5].map(n=>f.format(n)),f.formatToParts(-1234.5)]);
  }
  for (const unitDisplay of ['short','narrow','long']) {
    const f = new Intl.NumberFormat(locale,{style:'unit',unit:'kilometer',unitDisplay});
    emit([locale,unitDisplay,[-1,0,1,2,5,1.5].map(n=>f.format(n)),f.formatToParts(-1234.5),f.resolvedOptions()]);
  }
}
for(const locale of ['pl','ru','ar-EG']) {
  for(const unit of ['second','meter','gram']) {
    const f = new Intl.NumberFormat(locale,{style:'unit',unit,unitDisplay:'long'});
    emit([locale,unit,[0,1,2,3,5,11,21,101,1.5].map(n=>f.format(n))]);
  }
  const f = new Intl.NumberFormat(locale,{style:'currency',currency:'USD',currencyDisplay:'name',maximumFractionDigits:0,minimumFractionDigits:0});
  emit([locale,'name',[0,1,2,3,5,11,21,101,1.5].map(n=>f.format(n))]);
}
for(const currency of ['USD','JPY','KWD','CLF','ZZZ']) {
  for(const digits of [{},{minimumFractionDigits:1},{maximumFractionDigits:1},{minimumFractionDigits:4},{maximumSignificantDigits:3},
    {minimumFractionDigits:2,maximumFractionDigits:2,roundingIncrement:25},
    {minimumFractionDigits:2,trailingZeroDisplay:'stripIfInteger'},
    {maximumFractionDigits:1,roundingMode:'floor'},
    {minimumFractionDigits:1,maximumFractionDigits:3,maximumSignificantDigits:3,roundingPriority:'morePrecision'}]) {
    const options=Object.assign({style:'currency',currency},digits);
    const f = new Intl.NumberFormat('en-US', options);
    emit([options,f.resolvedOptions(),[-1.375,0,1,1.375,1234.567].map(n=>f.format(n))]);
  }
}
for(const signDisplay of ['auto','never','always','exceptZero','negative']) {
  const f = new Intl.NumberFormat('en-US',{style:'currency',currency:'USD',currencySign:'accounting',signDisplay});
  emit([signDisplay,[-Infinity,-1,-0,0,1,Infinity,NaN].map(n=>f.format(n))]);
}
emit((1234.5).toLocaleString('de',{style:'currency',currency:'EUR'}));
emit((12345678901234567890n).toLocaleString('en',{style:'currency',currency:'USD'}));
emit((12345678901234567890n).toLocaleString('en',{style:'unit',unit:'meter',unitDisplay:'long'}));
for(const options of [
  {style:'currency'}, {style:'unit'}, {currency:'US'}, {currency:'US1'}, {currency:'€UR'},
  {unit:'metre'}, {unit:'Meter'}, {unit:'meter-per-second-per-second'}, {unit:'-per-meter'},
  {currencyDisplay:'wide'}, {currencySign:'bank'}, {unitDisplay:'wide'},
  {style:'currency',currency:'USD',minimumFractionDigits:3,maximumFractionDigits:2},
  {style:'currency',currency:'USD',roundingIncrement:5,maximumSignificantDigits:3},
  {style:'currency',currency:'USD',roundingIncrement:25,minimumFractionDigits:1,maximumFractionDigits:2}
]) {
  try {new Intl.NumberFormat('en',options);emit('did not throw');}catch(e){emit(e.name);}
}
// Cache eviction recreates from slots, and equal currency codes with different
// displays/sign patterns remain independent.
const first = new Intl.NumberFormat('en',{style:'currency',currency:'USD',currencySign:'accounting'});
emit(first.format(-3));
for(let i=0;i<40;i++)new Intl.NumberFormat('en',{style:'unit',unit:'meter',unitDisplay:'long'}).format(i);
emit(first.format(-3));
