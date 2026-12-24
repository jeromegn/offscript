//! Decode a small forward-only decision tree. Duplicate shared tails so
//! every operation has one incoming accumulator and register window. Both
//! the duplicated code and every extra exit count against the usual budgets.
use super::{HEADER, MAX_STEPS, Op, Plan, Step, instruction, word};

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) enum Test {
    False,
    True,
    Nullish,
    NotNullish,
}

fn branch(byte: u8) -> Option<Test> {
    Some(if byte == Op::JumpFalse.primary() {
        Test::False
    } else if byte == Op::JumpTrue.primary() {
        Test::True
    } else if byte == Op::JumpNullish.primary() {
        Test::Nullish
    } else if byte == Op::JumpNotNullish.primary() {
        Test::NotNullish
    } else {
        return None;
    })
}

pub(super) fn decode(
    code: &[u8],
    record: usize,
    registers: u32,
    parameters: u32,
    steps: &mut [(u32, Step); MAX_STEPS],
    index: usize,
    at: usize,
) -> Option<Plan> {
    branch(*code.get(at)?)?;
    let mut tree = Tree {
        code,
        start: record.checked_add(HEADER)?,
        registers,
        steps,
        used: index,
        budget: MAX_STEPS - index,
        forks: 4,
    };
    tree.path(at)?;
    let steps = &tree.steps[..tree.used];
    let useful = steps
        .iter()
        .filter(|(_, op)| {
            matches!(
                op,
                Step::Get
                    | Step::Add(_)
                    | Step::Sub(_)
                    | Step::Mul(_)
                    | Step::Div(_)
                    | Step::Less(_)
            )
        })
        .take(2)
        .count();
    (useful >= 2).then(|| Plan {
        registers: registers as u16,
        parameters: parameters as u16,
        inline: None,
        steps: steps.to_vec(),
    })
}

struct Tree<'a> {
    code: &'a [u8],
    start: usize,
    registers: u32,
    steps: &'a mut [(u32, Step); MAX_STEPS],
    used: usize,
    budget: usize,
    forks: u8,
}

impl Tree<'_> {
    fn target(&self, at: usize) -> Option<usize> {
        let absolute = word(self.code, at + 1)? as usize;
        let offset = absolute.checked_sub(self.start)?;
        (offset >= at + 5 && offset < self.code.len()).then_some(offset)
    }

    fn path(&mut self, mut at: usize) -> Option<()> {
        loop {
            self.budget = self.budget.checked_sub(1)?;
            let byte = *self.code.get(at)?;
            if byte == Op::Jump.primary() {
                at = self.target(at)?;
                continue;
            }
            // Optional chaining explicitly loads undefined on its null
            // arm. The following ?? can only fall through there.
            if byte == Op::JumpNotNullish.primary()
                && matches!(
                    self.steps[..self.used].last(),
                    Some((_, Step::Undefined | Step::Null))
                )
            {
                self.target(at)?;
                at += 5;
                continue;
            }
            let next = self.used;
            self.used += 1;
            let pc = (HEADER + at) as u32;
            if let Some(test) = branch(byte) {
                self.forks = self.forks.checked_sub(1)?;
                // The jump arm follows immediately. The stored index is
                // where the fallthrough arm begins, independent of Store.
                self.path(self.target(at)?)?;
                self.steps[next] = (pc, Step::Branch(test, self.used as u16));
                at += 5;
                continue;
            }
            let (step, len) = instruction(&self.code[at..], self.registers)?;
            if matches!(step, Step::Call { .. }) {
                return None;
            }
            let done = matches!(step, Step::Return);
            self.steps[next] = (pc, step);
            if done {
                return Some(());
            }
            at += len;
        }
    }
}
