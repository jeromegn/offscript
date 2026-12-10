//! Forward rewrites that build each instruction list anew.
//!
//! `InstructionsCursor` edits a list in place: replacing a call and its
//! arguments with code of another length moves every instruction after it, so
//! a pass that rewrites k sites of an n-instruction list costs O(n k). A
//! `Rewriter` instead moves the list's instructions, in order, into a new list.
//! Everything before the current instruction is already in that list, as the
//! cursor would show it after the edits so far, so a call's arguments are its
//! tail and replacing them costs only their length. The rewrite visits each
//! instruction once, before the lists nested in it, as a cursor walk does.
use crate::cursor::{argument_slices_before, arguments_before, call_arguments_start, stack_effect};
use crate::{InstructionsList, InstructionsListWrapped, WatInstruction, WatModule};

/// The rewritten part of the list being rewritten.
pub struct Rewriter<'a> {
    module: &'a WatModule,
    output: InstructionsList,
}

impl<'a> Rewriter<'a> {
    pub fn module(&self) -> &'a WatModule {
        self.module
    }

    /// The instructions before the current one, as rewritten so far.
    pub fn output(&self) -> &[WatInstruction] {
        &self.output
    }

    /// The arguments of `instruction`, which is current: as
    /// `InstructionsCursor::get_call_arguments`.
    pub fn arguments(&self, instruction: &WatInstruction) -> Vec<Vec<WatInstruction>> {
        arguments_before(self.module, &self.output, stack_effect(self.module, instruction).0)
    }

    /// Borrow operand instructions until this rewriter is next mutated.
    pub fn argument_slices(&self, instruction: &WatInstruction) -> Vec<&[WatInstruction]> {
        argument_slices_before(self.module, &self.output, stack_effect(self.module, instruction).0)
    }

    /// Replace `call`, which is current, and its arguments with `code`, and
    /// return what was replaced, the call last: as
    /// `InstructionsCursor::replace_current_call_with_arguments`. `None`, with
    /// nothing replaced, for an instruction other than a call of a known
    /// function.
    pub fn replace_call_with_arguments(
        &mut self,
        call: &WatInstruction,
        code: InstructionsList,
    ) -> Option<InstructionsList> {
        let WatInstruction::Call(name) = call else {
            return None;
        };
        let params = self.module.get_function(name)?.params.len();
        let start = call_arguments_start(self.module, &self.output, params);
        let mut old: InstructionsList = self.output.drain(start..).collect();
        old.push(call.clone());
        self.output.extend(code);
        Some(old)
    }

    /// Append rewritten instructions.
    pub fn extend(&mut self, code: impl IntoIterator<Item = WatInstruction>) {
        self.output.extend(code);
    }

    /// Replace the last `count` rewritten instructions with `code`.
    pub fn replace_tail(&mut self, count: usize, code: impl IntoIterator<Item = WatInstruction>) {
        self.output.truncate(self.output.len() - count);
        self.output.extend(code);
    }
}

/// The lists nested in a block-type instruction, in the order a cursor
/// enters them.
pub fn nested_lists(instruction: &WatInstruction) -> Vec<InstructionsListWrapped> {
    match instruction {
        WatInstruction::Block { instructions, .. } | WatInstruction::Loop { instructions, .. } => {
            vec![instructions.clone()]
        }
        WatInstruction::If { then, r#else } => {
            let mut lists = vec![then.clone()];
            lists.extend(r#else.clone());
            lists
        }
        WatInstruction::Try { try_block, catches, catch_all } => {
            let mut lists = vec![try_block.clone()];
            lists.extend(catches.iter().map(|(_, list)| list.clone()));
            lists.extend(catch_all.clone());
            lists
        }
        _ => Vec::new(),
    }
}

/// Rewrite `list` and the lists nested in it. `visit` gets each instruction
/// once, in order, and returns it to keep it, or `None` once it has written
/// its replacement into the rewriter. The lists nested in a kept instruction
/// are rewritten after it.
pub fn rewrite(
    module: &WatModule,
    list: &InstructionsListWrapped,
    visit: &mut impl FnMut(&mut Rewriter<'_>, WatInstruction) -> Option<WatInstruction>,
) {
    rewrite_list(module, list, &mut |rewriter, instruction| {
        let instruction = visit(rewriter, instruction)?;
        for nested in nested_lists(&instruction) {
            rewrite(module, &nested, &mut *visit);
        }
        Some(instruction)
    });
}

/// Rewrite `list` alone, as `rewrite` does; `visit` handles nested lists.
pub fn rewrite_list(
    module: &WatModule,
    list: &InstructionsListWrapped,
    visit: &mut impl FnMut(&mut Rewriter<'_>, WatInstruction) -> Option<WatInstruction>,
) {
    let input = std::mem::take(&mut *list.borrow_mut());
    let mut rewriter = Rewriter { module, output: Vec::with_capacity(input.len()) };
    for instruction in input {
        if let Some(instruction) = visit(&mut rewriter, instruction) {
            rewriter.output.push(instruction);
        }
    }
    *list.borrow_mut() = rewriter.output;
}

/// `rewrite`, but a list none of whose instructions `needs` accepts is
/// left as it is (only the lists nested in it are rewritten), since
/// rebuilding a long list costs a fresh allocation of its length. `visit`
/// must return every instruction `needs` rejects unchanged, without other
/// effects.
pub fn rewrite_where(
    module: &WatModule,
    list: &InstructionsListWrapped,
    needs: &impl Fn(&WatInstruction) -> bool,
    visit: &mut impl FnMut(&mut Rewriter<'_>, WatInstruction) -> Option<WatInstruction>,
) {
    if list.borrow().iter().any(needs) {
        rewrite_list(module, list, &mut |rewriter, instruction| {
            let instruction = visit(rewriter, instruction)?;
            for nested in nested_lists(&instruction) {
                rewrite_where(module, &nested, needs, &mut *visit);
            }
            Some(instruction)
        });
    } else {
        let nested: Vec<_> = list.borrow().iter().flat_map(nested_lists).collect();
        for nested in &nested {
            rewrite_where(module, nested, needs, &mut *visit);
        }
    }
}
