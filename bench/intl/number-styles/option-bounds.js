// Scalar option bounds and coercion, alongside the wider formatting matrix.
function emit(value) { print(JSON.stringify(value)); }
for(const locale of ['en-US','hi']) {
  for(const key of ['minimumIntegerDigits','minimumFractionDigits','maximumFractionDigits','minimumSignificantDigits','maximumSignificantDigits']) {
    for(const value of [undefined,0,1,2,21,22,100,101,-1,NaN,Infinity,'2',2n,Symbol('x')]) {
      const options={};options[key]=value;
      const label=[locale,key,typeof value,String(value)];
      try {const f=new Intl.NumberFormat(locale,options);emit([label,f.resolvedOptions(),f.format(1234.5678)]);}
      catch(e){emit([label,e.name]);}
    }
  }
  for(const localeMatcher of ['lookup','best fit','bad']) {
    try {const f=new Intl.NumberFormat(locale,{localeMatcher});emit([locale,localeMatcher,f.resolvedOptions()]);}
    catch(e){emit([locale,localeMatcher,e.name]);}
  }
}
