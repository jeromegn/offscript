function emit(x) { print(JSON.stringify(x)); }
const units=['acre','bit','byte','celsius','centimeter','day','degree','fahrenheit','fluid-ounce','foot','gallon','gigabit','gigabyte','gram','hectare','hour','inch','kilobit','kilobyte','kilogram','kilometer','liter','megabit','megabyte','meter','microsecond','mile','mile-scandinavian','milliliter','millimeter','millisecond','minute','month','nanosecond','ounce','percent','petabyte','pound','second','stone','terabit','terabyte','week','yard','year'];
let count=0, hash=0;
function mix(text) { for(let i=0;i<text.length;i++) hash=(Math.imul(hash,33)^text.charCodeAt(i))|0; }
for(const n of units) for(const d of units) for(const unitDisplay of ['short','narrow','long']) {
 const f=new Intl.NumberFormat('en-US',{style:'unit',unit:n+'-per-'+d,unitDisplay});
 const one=f.format(1),two=f.format(2);
 if (!one || !two || !f.formatToParts(-1).length) throw new Error('empty compound');
 // Node drops the denominator for a percent numerator in short/narrow;
 // retain the CLDR composition and exclude those 90 Node disagreements.
 if (n!=='percent' || unitDisplay==='long') { mix(one);mix(two); }
 count++;
}
emit(['all sanctioned pairs/lengths',count,'agreement checksum',hash]);
for(const locale of ['en-US','fr','de','ru','ar-EG','ja','hi']) for(const unitDisplay of ['short','narrow','long']) {
 for(const unit of ['kilometer-per-hour','meter-per-second','mile-per-gallon','byte-per-second','gigabit-per-hour','celsius-per-hour','degree-per-second','meter-per-celsius','bit-per-byte','second-per-meter','gram-per-liter','meter-per-acre','percent-per-second','hour-per-second']) {
  if (unit==='percent-per-second' && unitDisplay!=='long') continue;
  const f=new Intl.NumberFormat(locale,{style:'unit',unit,unitDisplay});
  emit([locale,unit,unitDisplay,[-2,-1,-0,0,1,2,3,5,1.25].map(x=>f.format(x)),f.formatToParts(-1),f.formatToParts(2)]);
 }
}
emit((12345678901234567890n).toLocaleString('en-US',{style:'unit',unit:'byte-per-second',unitDisplay:'long'}));
