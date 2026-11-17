// Option matrix written for this implementation, not imported from a suite.
const units=['years','months','weeks','days','hours','minutes','seconds','milliseconds','microseconds','nanoseconds'];
for(const style of ['long','short','narrow','digital'])for(const unit of units)for(const unitStyle of ['long','short','narrow','numeric','2-digit'])for(const display of ['auto','always']){
 const options={style,[unit]:unitStyle,[unit+'Display']:display};
 try{const f=new Intl.DurationFormat('en',options);print(JSON.stringify([options,f.resolvedOptions(),f.format({years:1,hours:2,minutes:0,seconds:3,milliseconds:456,microseconds:789,nanoseconds:123}),f.format({seconds:0})]));}
 catch(e){print(JSON.stringify([options,e.name]));}
}
