//! Count runtime entities and emit type names for startup attribution.
use anyhow::Result;
use wasmparser::{Parser,Payload,KnownCustom,Name};
fn main()->Result<()> {
 for path in std::env::args().skip(1) {
  let bytes=std::fs::read(&path)?;
  let mut types=0;let mut groups=0;let mut functions=0;let mut globals=0;let mut exports=0;let mut names=Vec::new();
  for p in Parser::new(0).parse_all(&bytes) { match p? {
   Payload::TypeSection(s)=>{groups=s.count();for g in s{types+=g?.types().len();}},
   Payload::FunctionSection(s)=>functions=s.count(),Payload::GlobalSection(s)=>globals=s.count(),Payload::ExportSection(s)=>exports=s.count(),
   Payload::CustomSection(s)=>if let KnownCustom::Name(reader)=s.as_known(){for n in reader{match n?{
    Name::Type(map)=>for n in map{let n=n?;names.push(format!("type {} {}",n.index,n.name));},
    _=>{}
   }}},_=>{}
  }}
  println!("{path}: bytes={} groups={groups} types={types} functions={functions} globals={globals} exports={exports}",bytes.len());
  for n in names {println!("{n}");}
 }
 Ok(())
}
