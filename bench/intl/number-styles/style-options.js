// Interactions between styles and the existing digit/notation surface.
function emit(value) { print(JSON.stringify(value)); }
for(const locale of ['en-US','fr','pl','ar-EG','ja','hi']) {
  for(const style of ['currency','unit']) {
    for(const display of (style==='currency'?['symbol','narrowSymbol','code','name']:['short','narrow','long'])) {
      for(const notation of ['standard','scientific','engineering','compact']) {
        for(const compactDisplay of ['short','long']) {
          const options = {style,notation,compactDisplay};
          if(style==='currency') {options.currency='USD';options.currencyDisplay=display;options.currencySign='accounting';}
          else {options.unit='meter';options.unitDisplay=display;}
          try {const f=new Intl.NumberFormat(locale,options);emit([locale,options,[-1000000,-1234.567,-0,0,1,2,1000000].map(n=>f.format(n)),f.formatToParts(-1234.567)]);}
          catch(e){emit([locale,options,e.name]);}
        }
      }
    }
  }
}
