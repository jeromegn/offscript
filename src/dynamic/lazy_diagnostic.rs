//! Opt-in lazy-call diagnostics. No guest roots, source text, or instance
//! handles are retained. The fixed history belongs to the Store and drops
//! with it. Success paths in Wasm do not call the diagnostic.
use super::*;

#[derive(Clone,Copy,Debug)]
pub(super) enum Action { Registered, Protected, Cleared, Retired, Acknowledge, NativeCache, NativeCompile, BytecodeFallback, DemandWithBytecode }
#[derive(Clone,Copy,Debug)]
struct Event { maintenance:u64, base:u32, count:u32, action:Action }
const EVENTS:usize=256;
pub(super) struct History {
    store:u64,
    maintenance:u64,
    events:[Option<Event>;EVENTS],
    next:usize,
    #[cfg(test)]
    pub(super) failure:Option<(u32,i32)>,
}
impl Default for History {
    fn default()->Self {Self{store:0,maintenance:0,events:[None;EVENTS],next:0,#[cfg(test)]failure:None}}
}
impl History {
    pub(super) fn begin(&mut self){self.maintenance+=1;}
    pub(super) fn record(&mut self,base:u32,count:u32,action:Action){
        let event=Event{maintenance:self.maintenance,base,count,action};
        self.events[self.next]=Some(event);self.next=(self.next+1)%EVENTS;
        eprintln!("ferroscript-lazy-history: store={} maintenance={} base={} count={} action={:?}",self.store,event.maintenance,event.base,event.count,event.action);
    }
}
pub(super) fn enabled()->bool {
    std::env::var_os("FERROSCRIPT_LAZY_CAST_DIAGNOSTICS").is_some_and(|s|s!="0")
}
pub(super) fn record<T:crate::embedding::Host>(store:&mut impl wasmtime::AsContextMut<Data=T>,id:u32,action:Action){
    if let Some(history)=store.as_context_mut().data_mut().ferroscript_mut().dynamic.as_mut().and_then(|s|s.lazy_diagnostic.as_mut()) {
        history.record(id,1,action);
    }
}
/// A foreground compile request for a function that still has a bytecode
/// record: the state in which the request used to be answered with the
/// background acknowledgement. Reads nothing unless the switch is set.
pub(super) fn demand<T:crate::embedding::Host>(caller:&mut wasmtime::Caller<'_,T>,runtime:wasmtime::Instance,memory:wasmtime::Memory,id:u32){
    if caller.data().ferroscript().dynamic.as_ref().is_none_or(|s|s.lazy_diagnostic.is_none()) {return;}
    let (Ok(directory),Ok(count))=(global_i32(caller,runtime,RuntimeGlobal::Tier0Directory),global_i32(caller,runtime,RuntimeGlobal::Tier0Count)) else {return};
    if directory==0 || id>=count as u32 {return;}
    let bytes=memory.data(&*caller);
    let word=|at:usize|bytes.get(at..at.checked_add(4)?).map(|b|u32::from_le_bytes(b.try_into().unwrap()));
    let Some(header)=word(directory as usize+id as usize*4).filter(|&header|header!=0) else {return};
    let threshold=word(header as usize+12);
    eprintln!("ferroscript-lazy-demand: id={id} header={header} threshold={threshold:?}");
    record(caller,id,Action::DemandWithBytecode);
}

/// Called only when enabled, once after the dynamic compiler is installed.
pub(super) fn install<T:crate::embedding::Host>(store:&mut wasmtime::Store<T>,runtime:wasmtime::Instance)->Result<()> {
    let state=store.data_mut().ferroscript_mut().dynamic.as_mut().context("dynamic state")?;
    state.lazy_diagnostic=Some(Box::new(History{store:state.id,..Default::default()}));
    if let Some(program)=&state.lazy {state.lazy_diagnostic.as_mut().unwrap().record(0,program.functions() as u32,Action::Registered);}
    let callback=wasmtime::Func::wrap(&mut *store,|mut caller:wasmtime::Caller<'_,T>,id:i32,stage:i32,value:Option<wasmtime::Func>| {
        failed(&mut caller,id as u32,stage,value);
    });
    runtime.get_cached_global(&mut *store,export_key!("global/fs_lazy_cast_diagnostic")).context("lazy diagnostic global")?
        .set(store,wasmtime::Val::FuncRef(Some(callback))).map_err(|e|anyhow::anyhow!("{e:#}"))
}
fn failed<T:crate::embedding::Host>(caller:&mut wasmtime::Caller<'_,T>,id:u32,stage:i32,value:Option<wasmtime::Func>){
    let runtime=caller.data().ferroscript().dynamic.as_ref().unwrap().runtime;
    let actual=value.map(|f| {
        let ty=f.ty(&*caller);
        let signature=format!("{:?} -> {:?}",ty.params().collect::<Vec<_>>(),ty.results().collect::<Vec<_>>());
        let owner=f.ferroscript_defining_instance(&mut *caller);
        let acknowledge=runtime.get_cached_func(&mut *caller,export_key!("func/fs_lazy_compile")).is_some_and(|a|a.to_raw(&mut *caller)==f.to_raw(&mut *caller));
        (signature,owner,acknowledge)
    });
    let realm=runtime.get_cached_global(&mut *caller,export_key!("global/fs_realm_tag")).and_then(|g|g.get(&mut *caller).i32());
    let directory=runtime.get_cached_global(&mut *caller,export_key!("global/fs_tier0_directory")).and_then(|g|g.get(&mut *caller).i32());
    let count=runtime.get_cached_global(&mut *caller,export_key!("global/fs_tier0_count")).and_then(|g|g.get(&mut *caller).i32());
    let key=runtime.get_cached_global(&mut *caller,export_key!("global/fs_lazy_key")).and_then(|g|g.get(&mut *caller).i64());
    let header=runtime.get_cached_memory(&mut *caller,export_key!("memory")).and_then(|memory|{
        let bytes=memory.data(&*caller);
        let word=|at:usize|bytes.get(at..at.checked_add(4)?).map(|b|u32::from_le_bytes(b.try_into().unwrap()));
        let directory=u32::try_from(directory?).ok()?;
        if directory==0 || id>=u32::try_from(count?).ok()? {return None;}
        let record=word(directory as usize+id as usize*4)?;
        if record==0 {return Some((0,None,None,None,None));}
        Some((record,word(record as usize+8),word(record as usize+12),word(record as usize+16),word(record as usize+20)))
    });
    let state=caller.data_mut().ferroscript_mut().dynamic.as_mut().unwrap();
    let which=if stage==0 {"compiler"}else{"returned entry"};
    eprintln!("ferroscript-lazy-cast-failure: store={} id={id} cast={which} actual=(signature,instance,acknowledge)={actual:?} realm={realm:?} directory={directory:?} count={count:?} header=(address,counter,threshold,candidate,flags)={header:?}",state.id);
    let namespace=state.lazy_scripts.iter().find(|s|id>=s.base && id-s.base<s.program.functions() as u32);
    eprintln!("ferroscript-lazy-cast-namespace: (base,count,key,dynamic)={:?}; root-program={:?}; runtime-key={key:?}",namespace.map(|s|(s.base,s.program.functions(),s.program.key,s.dynamic_key.is_some())),state.lazy.as_ref().map(|p|(p.key,p.functions())));
    eprintln!("ferroscript-lazy-cast-directory: next-id={} capacity={} namespace-count={}",state.next_lazy_base(),state.tier0_capacity,state.lazy_scripts.len());
    if let Some(script)=namespace {
        if let Some(function)=script.program.function((id-script.base) as usize) {
            let c=&function.candidate;
            eprintln!("ferroscript-lazy-cast-source: script-index={} candidate-script={} bytes={}..{} kind={:?} identity={:?}",script.script_index,c.script,c.start,c.end,c.kind,script.program.scripts.get(c.script as usize).map(|s|s.identity));
        }
    }
    if let Some((_,Some(owner),_))=&actual {
        eprintln!("ferroscript-lazy-cast-owner: runtime={} ordinary={:?} dynamic={:?}",*owner==runtime,
            state.script_instances.iter().find(|(i,_,_)|i==owner).map(|(_,code,base)|(code,base)),
            state.releasable.iter().find(|u|u.instance==Some(*owner)).map(|u|(&u.code,u.namespace)));
    }
    if let Some(history)=state.lazy_diagnostic.as_mut() {
        #[cfg(test)] {history.failure=Some((id,stage));}
        eprintln!("ferroscript-lazy-cast-maintenance: calls={} retained-history-limit={EVENTS}",history.maintenance);
        for index in (history.next..EVENTS).chain(0..history.next) {
            if let Some(event)=history.events[index].filter(|e|id>=e.base && id-e.base<e.count) {
                eprintln!("ferroscript-lazy-cast-history: maintenance={} base={} count={} action={:?}",event.maintenance,event.base,event.count,event.action);
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn enable_for_test<T:crate::embedding::Host>(store:&mut wasmtime::Store<T>,runtime:wasmtime::Instance)->Result<()> {install(store,runtime)}
#[cfg(test)]
pub(crate) fn last_failure<T:crate::embedding::Host>(store:&wasmtime::Store<T>)->Option<(u32,i32)> {
    store.data().ferroscript().dynamic.as_ref()?.lazy_diagnostic.as_ref()?.failure
}
