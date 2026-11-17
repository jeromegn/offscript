function emit(x) { print(JSON.stringify(x)); }
const units=['acre','bit','byte','celsius','centimeter','day','degree','fahrenheit','fluid-ounce','foot','gallon','gigabit','gigabyte','gram','hectare','hour','inch','kilobit','kilobyte','kilogram','kilometer','liter','megabit','megabyte','meter','microsecond','mile','mile-scandinavian','milliliter','millimeter','millisecond','minute','month','nanosecond','ounce','percent','petabyte','pound','second','stone','terabit','terabyte','week','yard','year'];
for(const n of units) for(const d of units) for(const unitDisplay of ['short','narrow','long']) {
 const unit=n+'-per-'+d;
 try { const f=new Intl.NumberFormat('en-US',{style:'unit',unit,unitDisplay});emit([unit,unitDisplay,[-1,1,2,1.25].map(x=>f.format(x))]); }
 catch(e){emit([unit,unitDisplay,e.name,e.message]);}
}
