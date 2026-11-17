function emit(x){print(JSON.stringify(x));}
for(const name of ['Locale','supportedValuesOf','DisplayNames','Segmenter','DurationFormat']){Intl[name]=3;const d=Object.getOwnPropertyDescriptor(Intl,name);emit([name,d.value,d.get,d.set,d.writable,d.enumerable,d.configurable]);}
for(const name of ['Locale','supportedValuesOf','DisplayNames','Segmenter','DurationFormat']){emit(delete Intl[name]);emit(Object.getOwnPropertyDescriptor(Intl,name));}
emit(new Intl.NumberFormat('en').format(1));
