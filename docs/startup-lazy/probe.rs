//! Experimental Linux x86-64 phase counter; copied into each instrumented crate.
//! Counters are per current thread, exclude kernel. Disabled unless STARTUP_PROBE=1.
use std::{cell::RefCell, sync::OnceLock, time::Instant, vec::Vec};
#[repr(C)] #[derive(Default,Clone,Copy)]
struct Timeval { sec:i64, usec:i64 }
#[repr(C)] #[derive(Default,Clone,Copy)]
struct Usage { user:Timeval, sys:Timeval, rest:[i64;14] }
unsafe extern "C" { fn syscall(n:i64,...)->i64; fn read(fd:i32,p:*mut u64,n:usize)->isize; fn getrusage(who:i32,p:*mut Usage)->i32; fn clock_gettime(id:i32,p:*mut Timeval)->i32; }
#[repr(C)] struct Attr { kind:u32,size:u32,config:u64,period:u64,sample_type:u64,read_format:u64,flags:u64,other:[u64;10] }
fn open(config:u64)->i32 {
    let attr=Attr{kind:0,size:128,config,period:0,sample_type:0,read_format:0,flags:(1<<5)|(1<<6),other:[0;10]};
    unsafe { syscall(298,&attr as *const Attr,0i32,-1i32,-1i32,0u64) as i32 }
}
thread_local! {static FDS: (i32,i32)= (open(1),open(0)); static ROWS:RefCell<Vec<(&'static str,[u64;7])>>=const{RefCell::new(Vec::new())};}
fn enabled()->bool { static ENABLED:OnceLock<bool>=OnceLock::new();*ENABLED.get_or_init(||std::env::var_os("STARTUP_PROBE").is_some()) }
fn now()->[u64;5] {
    let (mut ins,mut cyc)=(0,0);FDS.with(|&(i,c)| unsafe{read(i,&mut ins,8);read(c,&mut cyc,8);});
    let mut u=Usage::default();unsafe{getrusage(1,&mut u);}
    [ins,cyc,(u.user.sec*1_000_000+u.user.usec) as u64,(u.sys.sec*1_000_000+u.sys.usec) as u64,u.rest[4] as u64]
}
pub struct Span {name:&'static str,start:Instant,counts:[u64;5],start_ns:u64}
pub fn span(name:&'static str)->Option<Span> {enabled().then(||Span{name,start:Instant::now(),counts:now(),start_ns:{let mut t=Timeval::default();unsafe{clock_gettime(1,&mut t);} (t.sec as u64)*1_000_000_000+t.usec as u64}})}
impl Drop for Span {fn drop(&mut self){let n=now();let mut row=[0;7];for i in 0..5{row[i]=n[i].saturating_sub(self.counts[i]);}row[5]=self.start.elapsed().as_nanos() as u64;row[6]=self.start_ns;ROWS.with(|rows|rows.borrow_mut().push((self.name,row)));}}
pub fn flush(){if enabled(){ROWS.with(|rows|for (name,r) in rows.borrow_mut().drain(..){eprintln!("sprobe,{name},{},{},{},{},{},{},{}",r[0],r[1],r[2],r[3],r[4],r[5],r[6]);});}}
