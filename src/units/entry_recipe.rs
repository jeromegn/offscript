//! The script exception boundary as small portable metadata. Data-only units
//! need this one function, not the generated native compiler runtime view.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntryRecipe {
    locals: Vec<(String, LocalType)>,
    body: Vec<Op>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
enum LocalType { I32, I64, F32, F64, Any, Ref(String, bool) }
impl LocalType {
    fn capture(ty: &T) -> Option<Self> {
        Some(match ty {
            T::I32 => Self::I32, T::I64 => Self::I64, T::F32 => Self::F32,
            T::F64 => Self::F64, T::Anyref => Self::Any,
            T::Ref(name, nullable) => Self::Ref(name.to_string(), *nullable == tarnik_ast::Nullable::True),
            _ => return None,
        })
    }
    fn restore(&self) -> T {
        match self {
            Self::I32 => T::I32, Self::I64 => T::I64, Self::F32 => T::F32,
            Self::F64 => T::F64, Self::Any => T::Anyref,
            Self::Ref(name, true) => T::ref_null(name.as_str()),
            Self::Ref(name, false) => T::r#ref(name.as_str()),
        }
    }
}
// Keep the boundaries entry()/page_functions() rewrite as structured
// instructions. Other instructions remain immutable WAT, with separators.
#[derive(Clone, Debug, Serialize, Deserialize)]
enum Op {
    Raw(String), Call(String), I32(i32), GlobalSet(String), LocalGet(String), Throw(String),
    Try(Vec<Op>, Vec<(String, Vec<Op>)>, Option<Vec<Op>>),
}
impl Op {
    fn capture(op: &W) -> Self {
        let list = |ops: &[W]| ops.iter().map(Self::capture).collect();
        match op {
            W::Call(name) => Self::Call(name.to_string()),
            W::I32Const(value) => Self::I32(*value),
            W::GlobalSet(name) => Self::GlobalSet(name.to_string()),
            W::LocalGet(name) => Self::LocalGet(name.to_string()),
            W::Throw(name) => Self::Throw(name.to_string()),
            W::Try { try_block, catches, catch_all } => Self::Try(list(&try_block.borrow()),
                catches.iter().map(|(tag, ops)| (tag.to_string(), list(&ops.borrow()))).collect(),
                catch_all.as_ref().map(|ops| list(&ops.borrow()))),
            _ => Self::Raw(crate::allocator::flat_body(&op.to_string())),
        }
    }
    fn restore(&self) -> W {
        let list = |ops: &[Self]| ops.iter().map(Self::restore).collect();
        match self {
            Self::Raw(text) => W::Identifier(text.clone()),
            Self::Call(name) => W::call(name.as_str()),
            Self::I32(value) => W::i32_const(*value),
            Self::GlobalSet(name) => W::global_set(name.as_str()),
            Self::LocalGet(name) => W::local_get(name.as_str()),
            Self::Throw(name) => W::throw(name.as_str()),
            Self::Try(body, catches, catch_all) => W::r#try(list(body),
                catches.iter().map(|(tag, ops)| (tag.as_str().into(), list(ops))).collect(),
                catch_all.as_ref().map(|ops| list(ops))),
        }
    }
}
impl EntryRecipe {
    pub(super) fn capture(function: &WatFunction) -> Option<Self> {
        if !function.params.is_empty() || function.results != [T::I32] { return None; }
        Some(Self {
            locals: function.locals.iter().map(|(name, ty)| Some((name.to_string(), LocalType::capture(ty)?))).collect::<Option<_>>()?,
            body: function.body.borrow().iter().map(Op::capture).collect(),
        })
    }
    pub(super) fn restore(&self) -> WatFunction {
        let mut function = WatFunction::new("outer_init");
        function.results.push(T::I32);
        for (name, ty) in &self.locals { function.add_local_exact(name.as_str(), ty.restore()); }
        function.set_body(self.body.iter().map(Op::restore).collect());
        function
    }
}
