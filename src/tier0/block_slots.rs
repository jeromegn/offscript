//! Unobservable lexical environments live in the existing invocation window.
//! A lexical layout is still kept by the emitter for cleanup/Annex B, but it
//! adds no Scope to a closure's chain. Re-entering resets every cell to TDZ.
use super::*;
#[derive(Clone, Copy)]
pub(super) struct FrameBinding { pub register: u16, pub key: u32, pub constant: bool }
pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FERROSCRIPT_TIER0_BLOCK_SLOTS").is_none_or(|v| v != "0"))
}
impl<'a> Emitter<'a, '_> {
    pub(super) fn frame_binding(&self, id: &IdentifierReference<'a>) -> Option<FrameBinding> {
        let symbol = self.scopes.get_reference(id.reference_id.get()?).symbol_id()?;
        self.frame_bindings.get(&symbol).copied()
    }
    pub(super) fn frame_name(&self, name: &str) -> Option<FrameBinding> {
        let (layout, position) = self.environments.iter().rev().find_map(|&index| {
            let layout = &self.body.layouts[index];
            layout.bindings.iter().position(|b| &self.body.names[b.key as usize] == name).map(|position| (layout, position))
        })?;
        let first = layout.frame?;
        let binding = &layout.bindings[position];
        Some(FrameBinding { register: first + position as u16, key: binding.key, constant: binding.flags & 1 != 0 })
    }
    pub(super) fn frame_op(&mut self, op: Op, binding: FrameBinding) {
        self.reg_op(op, binding.register);
        self.body.fixups.push(self.body.code.len() as u32);
        self.body.code.extend(binding.key.to_le_bytes());
    }
    pub(super) fn frame_range(&mut self, op: Op, first: u16, count: u16) {
        self.reg_op(op, first); self.word(count);
    }
    pub(super) fn heap_environments(&self) -> Vec<usize> {
        if self.environments.iter().all(|&index| self.body.layouts[index].frame.is_none()) {
            return self.environments.clone();
        }
        let mut heap = Vec::with_capacity(self.heap_depth());
        heap.extend(self.environments.iter().copied().filter(|&index| self.body.layouts[index].frame.is_none()));
        heap
    }
    pub(super) fn heap_depth(&self) -> usize {
        self.environments.iter().filter(|&&index| self.body.layouts[index].frame.is_none()).count()
    }
    /// Reserve before expression temporaries; leave_block releases this exact
    /// interval. Large/uncertain layouts retain the original heap path.
    pub(super) fn frame_layout(&mut self, layout: &mut LexicalLayout) -> Option<()> {
        if !enabled() || layout.captured || self.dynamic_bindings || self.with_bindings || self.in_parameters
            || (!self.field_captures.direct && !self.island_sites.is_empty())
            || layout.bindings.is_empty() || self.next as usize + layout.bindings.len() > 384
            || layout.bindings.iter().any(|b| b.symbol == u32::MAX || b.flags & !11 != 0
                || self.field_captures.bindings.get(b.symbol as usize).is_none_or(|fact| fact.captured || fact.native_capture || fact.dynamic)) {
            return Some(());
        }
        let first = self.next;
        for binding in &layout.bindings {
            let register = self.temp()?;
            self.frame_bindings.insert(oxc_syntax::symbol::SymbolId::from_usize(binding.symbol as usize),
                FrameBinding { register, key: binding.key, constant: binding.flags & 1 != 0 });
        }
        layout.frame = Some(first);
        Some(())
    }
}
