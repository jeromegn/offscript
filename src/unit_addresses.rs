//! One base for a position-independent unit's addresses.
//!
//! A unit that is compiled before it is placed names each of its cells and
//! functions with an immutable import of its own, `$fs_unit_data_N` and
//! `$fs_unit_code_N`, which its linker sets (dynamic.rs,
//! `link_independent_script`). Reading one takes two loads: the import's
//! pointer from the instance, then the value. Both are invariant, so
//! Cranelift hoists them out of every loop that names them. A loop over a
//! large body with a cell for each property site then starts by loading, and
//! mostly spilling, every address the body might need, even when it runs
//! once or twice and takes few of its branches.
//!
//! The linker places the unit's data and its functions as two blocks, so
//! all but the canonical names keep their distances. This pass writes them as
//!
//! ```wat
//! global.get $fs_unit_data_A  i32.const N-A  i32.add
//! ```
//!
//! for the lowest such address A the unit's functions name. Only the base is
//! hoisted: Cranelift computes an addition of a constant again where it is
//! used. A name is excluded, since the linker may resolve it to an equal name
//! elsewhere in the store.
//!
//! The pass runs last. Earlier passes recognize an address by its global.
use std::collections::HashSet;
use tarnik_ast::{WatInstruction as W, WatModule};

const DATA: &str = "$fs_unit_data_";
const CODE: &str = "$fs_unit_code_";

/// Set `OFFSCRIPT_UNIT_ADDRESSES=0` to compare with individual imports.
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OFFSCRIPT_UNIT_ADDRESSES").is_none_or(|v| v != "0"))
}

/// Address reads rewritten, and the distinct imports they no longer need.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stats {
    pub reads: usize,
    pub globals: usize,
}

/// The data a unit places as one block: `start..end`, except its `names`.
struct Block {
    start: usize,
    end: usize,
    /// Each name's start and the furthest end of the names up to it.
    names: Vec<(usize, usize)>,
}

impl Block {
    fn new(start: usize, end: usize, names: &[(u32, Vec<u8>)]) -> Self {
        let mut names: Vec<_> = names.iter().map(|(at, text)| (*at as usize, *at as usize + text.len())).collect();
        names.sort_unstable();
        let mut furthest = 0;
        for (_, end) in &mut names {
            furthest = furthest.max(*end);
            *end = furthest;
        }
        Self { start, end, names }
    }

    fn moves_with_base(&self, address: usize) -> bool {
        let before = self.names.partition_point(|(at, _)| *at <= address);
        (self.start..self.end).contains(&address) && (before == 0 || self.names[before - 1].1 <= address)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Space {
    Data,
    Code,
}

struct Addresses {
    data: Block,
    code_start: usize,
}

impl Addresses {
    /// The address a read names, if it keeps its distance to the base.
    fn read(&self, instruction: &W) -> Option<(Space, i32)> {
        let W::GlobalGet(name) = instruction else { return None };
        let (space, number) = if let Some(number) = name.strip_prefix(DATA) {
            (Space::Data, number)
        } else {
            (Space::Code, name.strip_prefix(CODE)?)
        };
        let number: i32 = number.parse().ok()?;
        let address = usize::try_from(number).ok()?;
        let moves = match space {
            Space::Data => self.data.moves_with_base(address),
            Space::Code => address >= self.code_start,
        };
        moves.then_some((space, number))
    }
}

/// Rewrite the unit's functions. `data_start..data_end` is its data and
/// `names` the canonical names in it, as its linker gets them; `code_start`
/// is its first function's index.
pub(crate) fn run(module: &WatModule, data_start: usize, data_end: usize, names: &[(u32, Vec<u8>)], code_start: usize) -> Stats {
    let addresses = Addresses { data: Block::new(data_start, data_end, names), code_start };
    let functions = module.functions();
    let (mut data, mut code) = (None::<i32>, None::<i32>);
    for function in &functions {
        visit(&function.body.borrow(), &mut |instruction| {
            if let Some((space, number)) = addresses.read(instruction) {
                let base = match space { Space::Data => &mut data, Space::Code => &mut code };
                *base = Some(base.map_or(number, |base| base.min(number)));
            }
        });
    }
    if data.is_none() && code.is_none() {
        return Stats::default();
    }
    let base = |space| match space { Space::Data => data, Space::Code => code };
    // The base itself stays as it is, so a list two functions share is not
    // changed by its second visit.
    let distance = |instruction: &W| {
        let (space, number) = addresses.read(instruction)?;
        let base = base(space)?;
        (number != base).then_some((space, base, number))
    };
    let mut stats = Stats::default();
    let trace = std::env::var_os("OFFSCRIPT_TIER_STATS").is_some();
    let mut globals = HashSet::new();
    let data_base = data.map(|n| W::global_get(format!("{DATA}{n}")));
    let code_base = code.map(|n| W::global_get(format!("{CODE}{n}")));
    for function in functions {
        tarnik_ast::rewrite::rewrite_where(module, &function.body, &|instruction| distance(instruction).is_some(), &mut |rewriter, instruction| {
            let Some((space, base, number)) = distance(&instruction) else { return Some(instruction) };
            let get = match space { Space::Data => &data_base, Space::Code => &code_base };
            stats.reads += 1;
            if cfg!(test) || trace { globals.insert((space == Space::Code, number)); }
            rewriter.extend([get.as_ref().unwrap().clone(), W::I32Const(number - base), W::I32Add]);
            None
        });
    }
    stats.globals = globals.len();
    if trace && stats.reads != 0 {
        eprintln!("offscript-unit-addresses: {} reads of {} imports use a base", stats.reads, stats.globals);
    }
    stats
}

fn visit(list: &[W], see: &mut impl FnMut(&W)) {
    for instruction in list {
        see(instruction);
        crate::late_cleanup::for_each_list(instruction, |nested| visit(nested, see));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tarnik_ast::WatFunction;

    fn text(module: &WatModule, name: &str) -> String {
        let function = module.get_function(name).unwrap();
        let body = function.body.borrow().iter().map(|i| i.to_string()).collect::<Vec<_>>().join(" ");
        body.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn module(functions: Vec<(&str, Vec<W>)>) -> WatModule {
        let mut module = WatModule::new();
        for (name, body) in functions {
            let mut function = WatFunction::new(name);
            function.set_body(body);
            module.add_function(function);
        }
        module
    }

    fn data(address: usize) -> W { W::global_get(format!("$fs_unit_data_{address}")) }

    #[test]
    fn cells_and_codes_share_a_base_across_functions_and_nested_lists() {
        let module = module(vec![
            ("f", vec![
                data(2064), W::Drop,
                W::r#loop("$again", vec![data(2096), W::Drop, W::r#if(vec![data(2032), W::Drop], Some(vec![data(2064), W::Drop]))]),
            ]),
            ("g", vec![data(2128), W::Drop, W::global_get("$fs_unit_code_12"), W::Drop, W::global_get("$fs_unit_code_10"), W::Drop]),
        ]);
        assert_eq!(run(&module, 2000, 2160, &[], 10), Stats { reads: 5, globals: 4 });
        let f = text(&module, "f");
        assert!(f.starts_with("global.get $fs_unit_data_2032 i32.const 32 i32.add drop loop $again"), "{f}");
        assert!(f.contains("global.get $fs_unit_data_2032 i32.const 64 i32.add"), "{f}");
        assert!(!f.contains("$fs_unit_data_2064") && !f.contains("$fs_unit_data_2096"), "{f}");
        assert_eq!(text(&module, "g"), "global.get $fs_unit_data_2032 i32.const 96 i32.add drop \
            global.get $fs_unit_code_10 i32.const 2 i32.add drop global.get $fs_unit_code_10 drop");
        // A second run finds nothing left to move.
        assert_eq!(run(&module, 2000, 2160, &[], 10), Stats::default());
    }

    #[test]
    fn names_and_addresses_outside_the_unit_keep_their_imports() {
        // The linker may resolve "ab" (2000..2004) and "cd" (2016..2020) to
        // equal names anywhere in the store. 2004 and 2020 only follow them.
        let names = [(2016, b"c\0d\0".to_vec()), (2000, b"a\0b\0".to_vec())];
        let all = [1996, 2000, 2002, 2004, 2016, 2018, 2020, 2160];
        let module = module(vec![("f", all.iter().flat_map(|at| [data(*at), W::Drop]).collect()),
            ("g", vec![W::global_get("$fs_unit_source_2024"), W::Drop, W::global_get("$fs_unit_code_9"), W::Drop])]);
        let g = text(&module, "g");
        assert_eq!(run(&module, 2000, 2160, &names, 10), Stats { reads: 1, globals: 1 });
        assert_eq!(text(&module, "f"), "global.get $fs_unit_data_1996 drop global.get $fs_unit_data_2000 drop \
            global.get $fs_unit_data_2002 drop global.get $fs_unit_data_2004 drop global.get $fs_unit_data_2016 drop \
            global.get $fs_unit_data_2018 drop global.get $fs_unit_data_2004 i32.const 16 i32.add drop \
            global.get $fs_unit_data_2160 drop");
        assert_eq!(text(&module, "g"), g);
    }

    #[test]
    fn a_name_inside_a_longer_one_does_not_shorten_it() {
        let block = Block::new(100, 200, &[(100, vec![0; 40]), (110, vec![0; 4])]);
        assert!(!block.moves_with_base(120));
        assert!(block.moves_with_base(140));
    }
}
