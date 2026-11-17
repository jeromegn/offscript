function emit(v){print(JSON.stringify(v));}
const d=Object.getOwnPropertyDescriptor(Intl,'Locale');emit([typeof d.value,d.get,d.set,d.writable,d.enumerable,d.configurable]);
const L=d.value;emit(L===Intl.Locale);const old=Intl.Locale;Intl.Locale=3;emit(Intl.Locale);Object.defineProperty(Intl,'Locale',{value:old});emit(new old('en').toString());
emit([typeof Object.getOwnPropertyDescriptor(Intl.Locale.prototype,'calendar').get,Intl.Locale.prototype[Symbol.toStringTag]]);
