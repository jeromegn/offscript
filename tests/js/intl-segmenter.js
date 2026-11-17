function emit(x){print(JSON.stringify(x));}
const texts=['Hello, world! 123. Café.','a\u0308👨‍👩‍👧‍👦🇨🇦\r\nZ','One sentence. Two! Last?','Привет мир. 42','مرحبا بالعالم.','नमस्ते दुनिया।','a\ud800b\udc00c',''];
for(const locale of ['en','fr','de','ru','ar','hi','ja','zh-Hant'])for(const granularity of ['grapheme','word','sentence']) {
 const f=new Intl.Segmenter(locale,{granularity});emit([locale,granularity,f.resolvedOptions()]);
 for(const text of texts) {
  const s=f.segment(text);emit(Array.from(s));
  emit([-1,-0.5,0,1,2,3,text.length-1,text.length,NaN,Infinity,-Infinity].map(i=>s.containing(i)));
 }
}
for(const granularity of ['grapheme','sentence']){const f=new Intl.Segmenter('ja',{granularity});emit(Array.from(f.segment('日本語。ภาษาไทย。')));}
const f=new Intl.Segmenter('en',{granularity:'word'}),s=f.segment('one two'),a=s[Symbol.iterator](),b=s[Symbol.iterator]();emit([a.next(),a.next(),b.next(),a.next(),a.next(),a.next()]);
emit([a[Symbol.iterator]()===a,Object.prototype.toString.call(a),Object.prototype.toString.call(s)]);
for(const options of [null,{localeMatcher:'bad'},{granularity:'line'}]){try{new Intl.Segmenter('en',options);emit('no error');}catch(e){emit(e.name);}}
for(const op of [()=>Intl.Segmenter(),()=>f.segment(Symbol('x')),()=>s.containing(1n),()=>s.containing(Symbol('x')),()=>Intl.Segmenter.prototype.segment.call({}),()=>Object.getPrototypeOf(s).containing.call({}),()=>Object.getPrototypeOf(a).next.call({})]){try{op();emit('no error');}catch(e){emit(e.name);}}
emit(Array.from(f.segment({toString(){return 'abc';}})));emit(s.containing({valueOf(){return 4.9;}}));
class Sub extends Intl.Segmenter {}const sub=new Sub(new Intl.Locale('fr'));emit([sub instanceof Sub,sub.resolvedOptions(),Intl.Segmenter.length,String(Intl.Segmenter),String(Intl.Segmenter.prototype.segment)]);
emit(Intl.Segmenter.supportedLocalesOf([new Intl.Locale('fr'),'de','zz']));
