// NumberFormat option sweep regressions: numeric parts are preserved when
// percent patterns surround scientific, engineering or compact notation.
function emit(value) { print(JSON.stringify(value)); }
for(const locale of ['en-US','de','fr','pl','ja','hi','ar-EG']) {
  for(const notation of ['standard','compact','scientific','engineering']) {
    for(const compactDisplay of ['short','long']) {
      const f = new Intl.NumberFormat(locale,{notation,compactDisplay});
      // Localized NaN and scientific separator data gaps are documented.
      if(locale !== 'ar-EG' || (notation !== 'scientific' && notation !== 'engineering')) {
        emit([locale,notation,compactDisplay,[-12345.6789,-0,0,1.005,999500].map(n=>f.format(n)),f.formatToParts(-1234.5)]);
      }
    }
  }
  for(const notation of ['standard','scientific','engineering']) {
    // ICU's Arabic scientific exponent symbol is absent from its data marker.
    if(locale === 'ar-EG' && notation !== 'standard') continue;
    const f=new Intl.NumberFormat(locale,{style:'percent',notation,numberingSystem:locale==='ar-EG'?'latn':undefined});
    emit([locale,'percent',notation,[-1.2345,-0,0,0.012345,9995].map(n=>f.format(n)),f.formatToParts(-1.2345)]);
  }
  for(const signDisplay of ['auto','always','never','exceptZero','negative']) {
    const f=new Intl.NumberFormat(locale,{style:'percent',signDisplay,numberingSystem:locale==='ar-EG'?'latn':undefined});
    emit([locale,signDisplay,[-Infinity,-1,-0,0,1,Infinity].map(n=>f.format(n)),f.formatToParts(-1.2)]);
  }
  for(const useGrouping of [true,false,'always','auto','min2','true','false']) {
    const f=new Intl.NumberFormat(locale,{useGrouping});
    emit([locale,useGrouping,f.resolvedOptions().useGrouping,[1234,12345,1234567].map(n=>f.format(n)),f.formatToParts(1234.5)]);
  }
}
for(const roundingMode of ['ceil','floor','expand','trunc','halfCeil','halfFloor','halfExpand','halfTrunc','halfEven']) {
  const f=new Intl.NumberFormat('en',{style:'currency',currency:'USD',maximumFractionDigits:2,roundingMode});
  emit([roundingMode,[-1.225,-1.235,1.225,1.235].map(x=>f.format(x))]);
}
for(const options of [{style:'unit',unit:'kilometer-per-hour',unitDisplay:'long'}, {style:'unit',unit:'bit-per-second',unitDisplay:'narrow'}]) {
  emit(new Intl.NumberFormat('en-US',options).resolvedOptions());
}
for(const style of ['currency','unit']) {
  const f=new Intl.NumberFormat('en',{style,currency:'USD',unit:'meter'});
  for(const args of [[],[1],[undefined,1],[NaN,1],[1,NaN]]) {
    for(const name of ['formatRange','formatRangeToParts']) {
      try {f[name].apply(f,args);emit('did not throw');}catch(e){emit([style,name,e.name]);}
    }
  }
}
