use super::{Language, Mode, Options};
use anyhow::{Result, ensure};
use boa_ast::{Statement, StatementListItem, scope::Scope};
use boa_interner::{Interner, ToInternedString};
use boa_parser::{Parser, Source};
use ferroscript::repl::Repl;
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

pub(super) fn run(options: Options) -> Result<()> {
    let language = options.language.unwrap_or(Language::Js);
    ensure!(
        options.mode != Some(Mode::Native),
        "the REPL currently uses the generic backend; native TypeScript supports run/compile only"
    );
    ensure!(
        language != Language::Ts || options.mode == Some(Mode::Js),
        "TypeScript REPL requires --mode js explicitly; native mode is available for files with run/compile"
    );
    let terminal = std::io::stdin().is_terminal();
    let mut repl = Repl::new(Some(options.heap))?;
    let mut history = String::new();
    let mut emitted = if language == Language::Ts {
        ferroscript::checked_javascript("", false)?
    } else {
        String::new()
    };
    let initial_emitted = emitted.clone();
    let mut buffer = String::new();
    let mut explicit = false;
    let mut failed = false;
    if terminal {
        eprintln!(
            "Ferroscript {} REPL; .help for commands",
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
        if language == Language::Js {
            let mut interner = Interner::default();
            if matches!(
                Parser::new(Source::from_bytes(&buffer))
                    .parse_script(&Scope::default(), &mut interner),
                Err(boa_parser::Error::AbruptEnd)
            ) {
                continue;
            }
        }
        let result = (|| -> Result<String> {
            if language == Language::Ts {
                let combined = format!("{history}\n{buffer}\n");
                let javascript = ferroscript::checked_javascript(&combined, false)?;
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
                repl.evaluate(&echo_expression(&buffer)?)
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
    let mut interner = Interner::default();
    let script = Parser::new(Source::from_bytes(source))
        .parse_script(&Scope::default(), &mut interner)
        .map_err(|e| anyhow::anyhow!("JavaScript parse: {e}"))?;
    if let [StatementListItem::Statement(Statement::Expression(expression))] =
        script.statements().statements()
    {
        // Re-render the parsed expression, so a trailing semicolon/comment does
        // not become part of a console.log argument or execute it twice.
        Ok(format!(
            "console.log({});",
            expression.to_interned_string(&interner)
        ))
    } else {
        Ok(source.to_owned())
    }
}
