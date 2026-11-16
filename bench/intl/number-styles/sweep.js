function log(value) { print(JSON.stringify(value)); }
function nf(locale, options) {
  try {
    const f = new Intl.NumberFormat(locale, options);
    log([locale, options, f.resolvedOptions(), [-12345.6789, -0, 0, 0.012345, 1.005, 999500, Infinity, NaN].map(x => f.format(x)), f.formatToParts(-1234.5)]);
  } catch(e) { log([locale, options, e.name]); }
}
for (const locale of ['en-US', 'fr', 'de', 'pl', 'ar-EG', 'hi', 'ja']) {
  nf(locale, {});
  for (const notation of ['standard','scientific','engineering','compact']) for (const compactDisplay of ['short','long']) nf(locale, {notation, compactDisplay});
  for (const signDisplay of ['auto','always','never','exceptZero','negative']) nf(locale, {signDisplay});
  for (const useGrouping of [true,false,'auto','always','min2','true','false',0,1,'invalid']) nf(locale, {useGrouping});
  for (const roundingMode of ['ceil','floor','expand','trunc','halfCeil','halfFloor','halfExpand','halfTrunc','halfEven']) nf(locale, {roundingMode,maximumFractionDigits:2});
  for (const roundingPriority of ['auto','morePrecision','lessPrecision']) nf(locale, {roundingPriority,maximumFractionDigits:2,maximumSignificantDigits:3});
  for (const roundingIncrement of [1,2,5,10,20,25,50,100,200,250,500,1000,2000,2500,5000,3]) nf(locale, {roundingIncrement,minimumFractionDigits:2,maximumFractionDigits:2});
  for (const trailingZeroDisplay of ['auto','stripIfInteger']) nf(locale, {trailingZeroDisplay,minimumFractionDigits:2});
  for (const numberingSystem of ['latn','arab','thai','hanidec','roman','foobar','x','LATN']) nf(locale, {numberingSystem});
  for (const notation of ['standard','compact','scientific','engineering']) nf(locale, {style:'percent',notation});
}
