function emit(x) { print(JSON.stringify(x)); }
const units=['bit','byte','celsius','degree','fahrenheit','gigabit','gigabyte','kilobit','kilobyte','megabit','megabyte','percent','petabyte','terabit','terabyte'];
for(const locale of ['en-US','fr','de','ru','ar-EG','ja','hi']) for(const unit of units) for(const unitDisplay of ['short','narrow','long']) {
 const f=new Intl.NumberFormat(locale,{style:'unit',unit,unitDisplay});
 emit([locale,unit,unitDisplay,[-2,-1,-0,0,1,2,5,1.25].map(x=>f.format(x)),f.formatToParts(-1),f.formatToParts(2),f.resolvedOptions()]);
}
emit((1536).toLocaleString('fr',{style:'unit',unit:'byte',unitDisplay:'long'}));
emit((12345678901234567890n).toLocaleString('en-US',{style:'unit',unit:'gigabyte',unitDisplay:'narrow'}));
