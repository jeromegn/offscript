use super::{Language, Mode, Options};
use anyhow::{Result, ensure};
use oxc_ast::ast::Statement;
use oxc_span::GetSpan;
use offscript::repl::Repl;
use std::io::{BufRead, IsTerminal, Write};

const HELP: &str = ".help   Show commands
.exit   Exit (or Ctrl-D)
.reset  Discard all variables and compiled cells
.begin  Start an explicit multiline entry
.end    Evaluate that entry
.clear  Discard an unfinished entry

State and object identity persist; earlier cells are never executed again.
Single expressions print their result. JavaScript continues incomplete entries
automatically; use .begin/.end for multiline TypeScript. Evaluation is synchronous,
without HTTP, timers, async functions or generators. Each cell has a fuel limit.
Compiled cells remain in memory until .reset or exit.
";

pub(super) fn run(options: &Options) -> Result<()> {
    let language = options.language.unwrap_or(Language::Js);
    ensure!(
        options.mode != Some(Mode::Native),
        "the REPL checks TypeScript with TypeScript 7; --mode native supports run and compile only"
    );
    let terminal = std::io::stdin().is_terminal();
    let mut repl = Repl::new(Some(options.heap))?;
    // Keep only parsed built-ins across entries. Each check gets a fresh
    // program and a fresh region for the user's declarations and diagnostics.
    let libraries = std::cell::OnceCell::<offscript::LibraryCache>::new();
    let check = |source: &str| {
        let libraries = libraries.get_or_init(Default::default);
        offscript::target::on_compiler_thread("offscript-repl-check", |compiler| {
            libraries.scope(|| {
                compiler
                    .check_typescript(source, offscript::target::SCRIPT_DECLARATIONS)?
                    .javascript()
            })
        })
    };
    let mut history = String::new();
    let mut emitted = if language == Language::Ts {
        check("")?
    } else {
        String::new()
    };
    let initial_emitted = emitted.clone();
    let mut buffer = String::new();
    let mut explicit = false;
    let mut failed = false;
    if terminal {
        eprintln!(
            "Offscript {} REPL; .help for commands",
            if language == Language::Ts {
                "checked TypeScript"
            } else {
                "JavaScript"
            }
        );
    }
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    loop {
        if terminal {
            eprint!(
                "{}",
                if buffer.is_empty() && !explicit {
                    "> "
                } else {
                    "... "
                }
            );
            std::io::stderr().flush()?;
        }
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            ensure!(
                buffer.trim().is_empty(),
                "unfinished REPL entry at end of input"
            );
            break;
        }
        match line.trim() {
            ".exit" => break,
            ".help" => {
                eprint!("{HELP}");
                continue;
            }
            ".reset" => {
                repl = Repl::new(Some(options.heap))?;
                history.clear();
                emitted = initial_emitted.clone();
                buffer.clear();
                explicit = false;
                continue;
            }
            ".clear" => {
                buffer.clear();
                explicit = false;
                continue;
            }
            ".begin" => {
                explicit = true;
                continue;
            }
            ".end" => {
                explicit = false;
            }
            _ => {
                buffer.push_str(&line);
                if explicit {
                    continue;
                }
            }
        }
        if buffer.trim().is_empty() {
            continue;
        }
        // Parse once for multiline detection and expression echoing. The
        // checked TypeScript emitter supplies complete entries below.
        let javascript = if language == Language::Js {
            match prepare_entry(&buffer) {
                Ok(Some(cell)) => Some(Ok(cell)),
                Ok(None) => continue,
                Err(error) => Some(Err(error)),
            }
        } else { None };
        let result = (|| -> Result<String> {
            if language == Language::Ts {
                let combined = format!("{history}\n{buffer}\n");
                let javascript = check(&combined)?;
                let cell = javascript.strip_prefix(&emitted).ok_or_else(|| {
                    anyhow::anyhow!(
                        "this entry changes previously emitted code; use a standalone file"
                    )
                })?;
                let cell = echo_expression(cell.strip_prefix("\"use strict\";\n").unwrap_or(cell))?;
                let before = repl.evaluated_cells();
                let result = repl.evaluate(&cell);
                if repl.evaluated_cells() != before {
                    history = combined;
                    emitted = javascript;
                }
                result
            } else {
                repl.evaluate(&javascript.expect("JavaScript entry")?)
            }
        })();
        buffer.clear();
        match result {
            Ok(output) => {
                print!("{output}");
                std::io::stdout().flush()?;
            }
            Err(error) => {
                eprintln!("error: {error:#}");
                failed = true;
            }
        }
    }
    ensure!(terminal || !failed, "one or more REPL entries failed");
    Ok(())
}

fn echo_expression(source: &str) -> Result<String> {
    prepare_entry(source)?.ok_or_else(|| anyhow::anyhow!("JavaScript parse: unfinished entry"))
}

/// None means that more input can complete the entry. Other parse errors are
/// reported immediately, allowing the following cell to recover.
fn prepare_entry(source: &str) -> Result<Option<String>> {
    let arena = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script()).parse();
    if !parsed.diagnostics.is_empty() {
        if parsed.diagnostics.iter().all(|error| {
            error.message == "Unexpected end of file"
                || error.message.ends_with("but found `EOF`")
                || (error.message == "Missing catch or finally clause"
                    && parsed.program.body.last().is_some_and(|statement| {
                        error.labels.iter().any(|label| label.offset() >= statement.span().end)
                    }))
                || (!error.labels.is_empty() && error.labels.iter().all(|label| label.offset() as usize >= source.len()))
        }) {
            return Ok(None);
        }
        anyhow::bail!("JavaScript parse: {}", parsed.diagnostics[0]);
    }
    let program = parsed.program;
    let span = match (program.directives.as_slice(), program.body.as_slice()) {
        ([], [Statement::ExpressionStatement(statement)]) => Some(statement.expression.span()),
        ([directive], []) => Some(directive.expression.span),
        _ => None,
    };
    Ok(Some(if let Some(span) = span {
        // Slice the parsed expression instead of printing a second AST. This
        // preserves literal spelling and excludes trailing semicolons/comments.
        format!("console.log({});", &source[span.start as usize..span.end as usize])
    } else {
        source.to_owned()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_boundaries_and_expression_source() {
        for source in ["function f() {", "function f(", "(1 +", "let x =", "({a:",
            "try {}\n", "try {} // next line can catch\n", "if (true) try {}\n"] {
            assert!(prepare_entry(source).unwrap().is_none(), "{source}");
        }
        assert!(prepare_entry("let = ;").is_err());
        assert!(prepare_entry("function f() { try {} }").is_err());
        assert!(prepare_entry("try {}; x;").is_err());
        for (source, expected) in [
            ("value; // trailing comment", "console.log(value);"),
            ("'hello';", "console.log('hello');"),
            ("(1, 2);", "console.log((1, 2));"),
            ("`a${1}b`", "console.log(`a${1}b`);"),
            ("let x = 1; x;", "let x = 1; x;"),
        ] {
            assert_eq!(prepare_entry(source).unwrap().unwrap(), expected);
        }
    }
}
