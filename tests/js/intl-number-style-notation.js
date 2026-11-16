// Interactions between styles and the existing digit/notation surface.
function emit(value) { print(JSON.stringify(value)); }
for(const locale of ['en-US','fr','pl','ja','hi']) {
  for(const style of ['currency','unit']) {
    for(const display of (style==='currency'?['symbol','narrowSymbol','code','name']:['short','narrow','long'])) {
      if (locale === 'pl' && style === 'currency' && display === 'symbol') continue;
      for(const notation of ['standard','scientific','engineering','compact']) {
        for(const compactDisplay of ['short','long']) {
          const options = {style,notation,compactDisplay};
          if(style==='currency') {options.currency='USD';options.currencyDisplay=display;options.currencySign='accounting';}
          else {options.unit='meter';options.unitDisplay=display;}
          try {const f=new Intl.NumberFormat(locale,options);emit([locale,options,f.resolvedOptions(),[-1000000,-1234.567,-0,0,1,2,1000000].map(n=>f.format(n)),f.formatToParts(-1234.567)]);}
          catch(e){emit([locale,options,e.name]);}
        }
      }
    }
  }
}

for(const currency of ['JPY','USD','KWD','CLF']) for(const notation of ['standard','compact','scientific','engineering']) {
  for(const digits of [{},{minimumFractionDigits:1},{maximumFractionDigits:1},{minimumFractionDigits:0},{maximumFractionDigits:0},{maximumSignificantDigits:3}]) {
    const options=Object.assign({style:'currency',currency,notation},digits);
    const f=new Intl.NumberFormat('en-US',options);
    emit([options,f.resolvedOptions(),f.format(1234.5678)]);
  }
}

for(const locale of ['en-US','pl','ar-EG-u-nu-latn']) for(const notation of ['scientific','engineering']) {
  const f=new Intl.NumberFormat(locale,{notation,useGrouping:'always'});
  emit([locale,notation,f.format(BigInt('1'+'0'.repeat(2000))),f.format('1e-2000'),f.formatToParts('1e-2000')]);
}

for(const currency of ['AFN','ALL','COP','HUF','IDR','IQD','IRR','KPW','LAK','LBP','MGA','MMK','PKR','SLL','SOS','SYP','YER','MRO','ADP','BYR','STD']) {
  const f=new Intl.NumberFormat('en-US',{style:'currency',currency,currencyDisplay:'code'});
  emit([currency,f.resolvedOptions(),f.format(1234.567)]);
}

// More than 16 nested decimal annotations takes the interval sweep; verify
// grouping, signs, fractions and surrounding style patterns stay exact.
const wide=BigInt('1234567890'.repeat(50));
for(const locale of ['en-US','hi','ar-EG']) for(const style of ['decimal','currency','unit']) {
  const f=new Intl.NumberFormat(locale,{style,currency:'USD',unit:'meter'});
  const n=locale==='ar-EG' && style==='unit' ? BigInt('1'+'0'.repeat(499)) : wide;
  emit([locale,style,f.format(-n),f.formatToParts(-n)]);
}

// Overflowing numeric strings become infinity; BigInts remain exact, and
// underflowing strings retain their mathematical value for scientific use.
for(const style of ['decimal','currency','unit']) for(const notation of ['standard','scientific']) {
  const f=new Intl.NumberFormat('en-US',{style,notation,currency:'USD',currencySign:'accounting',unit:'meter',unitDisplay:'long'});
  emit([style,notation,['1e2000','-1e2000','9'.repeat(400),'1e-2000'].map(x=>f.format(x)),f.formatToParts('-1e2000')]);
}

for (const style of ['decimal','currency','unit']) {
  const f=new Intl.NumberFormat('en-US',{style,currency:'USD',unit:'meter'});
  emit([style,['0001','-0000','00.05','+0001e+2'].map(x=>f.format(x))]);
}
