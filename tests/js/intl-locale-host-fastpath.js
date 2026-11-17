function emit(x){print(JSON.stringify(x));}
const tags=['en-us','iw-IL','en-u-ca-islamicc','EN-latn-US-u-kn-true','de-t-en-us-h0-hybrid','fr-CA','ar-EG','en-u-kn-yes','en-t-d0-name','en-u-ca-ethiopic-amete-alem'];
for(const tag of tags)emit(Intl.getCanonicalLocales(tag));
const large='en-u-'+Array.from({length:80},(_,i)=>'abc'+String(i).padStart(3,'0')).join('-');
for(const tag of [large,'en-ä','en-💩','not_a_tag']){try{emit(['tag',Intl.getCanonicalLocales(tag)[0].length]);}catch(e){emit(['tag',e.name]);}}
const n=new Intl.NumberFormat('ar-EG',{style:'unit',unit:'byte-per-second'});
for(let i=0;i<100;i++){Intl.getCanonicalLocales(tags[i%tags.length]);n.format(i);}
emit(n.format(1234.5));emit(n.formatToParts(-1234.5));emit(Intl.NumberFormat.supportedLocalesOf(tags));
