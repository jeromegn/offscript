//! Opaque JS/internal-reference conversion imports, inserted only for GC ops.
//! Type/field identities are isolated by the compiler's author-GC domain.
use super::{api, Result};
use wasm_encoder::{reencode::{Reencode,RoundtripReencoder},ImportSection,TypeSection,Module,SectionId,EntityType,ValType,Instruction};
use wasmparser::{Parser,Payload,TypeRef,Operator};
use std::convert::Infallible;
pub(super) struct Bridges{functions:u32,types:u32,imports_written:bool}
impl Bridges {
    fn imports(&self,section:&mut ImportSection){section.import("ferroscript.gc.v1","internalize",EntityType::Function(self.types));section.import("ferroscript.gc.v1","externalize",EntityType::Function(self.types+1));}
}
impl Reencode for Bridges {
    type Error=Infallible;
    fn function_index(&mut self,index:u32)->std::result::Result<u32,wasm_encoder::reencode::Error<Infallible>>{Ok(if index>=self.functions{index+2}else{index})}
    fn parse_type_section(&mut self,section:&mut TypeSection,reader:wasmparser::TypeSectionReader<'_>)->std::result::Result<(),wasm_encoder::reencode::Error<Infallible>>{
        wasm_encoder::reencode::utils::parse_type_section(self,section,reader)?;
        section.ty().function([ValType::EXTERNREF],[ValType::Ref(wasm_encoder::RefType::ANYREF)]);section.ty().function([ValType::Ref(wasm_encoder::RefType::ANYREF)],[ValType::EXTERNREF]);Ok(())
    }
    fn parse_import_section(&mut self,section:&mut ImportSection,reader:wasmparser::ImportSectionReader<'_>)->std::result::Result<(),wasm_encoder::reencode::Error<Infallible>>{
        wasm_encoder::reencode::utils::parse_import_section(self,section,reader)?;self.imports(section);self.imports_written=true;Ok(())
    }
    fn intersperse_section_hook(&mut self,module:&mut Module,_after:Option<SectionId>,before:Option<SectionId>)->std::result::Result<(),wasm_encoder::reencode::Error<Infallible>>{
        if !self.imports_written&&!matches!(before,Some(SectionId::Type|SectionId::Import|SectionId::Custom)) {
            let mut imports=ImportSection::new();self.imports(&mut imports);module.section(&imports);self.imports_written=true;
        }Ok(())
    }
    fn instruction<'a>(&mut self,op:Operator<'a>)->std::result::Result<Instruction<'a>,wasm_encoder::reencode::Error<Infallible>>{
        match op {Operator::AnyConvertExtern=>Ok(Instruction::Call(self.functions)),Operator::ExternConvertAny=>Ok(Instruction::Call(self.functions+1)),other=>wasm_encoder::reencode::utils::instruction(self,other)}
    }
}
pub(super) fn convert(bytes:&[u8])->Result<Vec<u8>> {
    let mut functions=0;let mut types=0;
    for payload in Parser::new(0).parse_all(bytes){match payload.map_err(|e|api(0,e.to_string()))?{
        Payload::TypeSection(section)=>for group in section {types+=group.map_err(|e|api(0,e.to_string()))?.types().len() as u32;},
        Payload::ImportSection(section)=>for import in section.into_imports(){if matches!(import.map_err(|e|api(0,e.to_string()))?.ty,TypeRef::Func(_)|TypeRef::FuncExact(_)){functions+=1;}},_=>{}
    }}
    let mut module=Module::new();Bridges{functions,types,imports_written:false}.parse_core_module(&mut module,Parser::new(0),bytes).map_err(|e|api(0,e.to_string()))?;
    let bytes=module.finish();if bytes.len()>super::MAX_MODULE_BYTES*2{return Err(api(0,"GC adapter module size limit exceeded"));}Ok(bytes)
}
