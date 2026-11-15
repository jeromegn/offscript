//! Adapt the pinned Tarnik formatter's result-less legacy try/catch to try_table.
//! This is deliberately NOT a parser for arbitrary WAT. First name branch targets,
//! since the added blocks change numeric branch depths. Unknown forms fail closed.
use anyhow::{Result, bail, ensure};

pub fn modernize(wat: &str) -> Result<String> {
    let wat = name_branches(wat)?;
    for line in wat.lines() {
        let instruction = line.trim();
        ensure!(
            !instruction.starts_with("rethrow") && !instruction.starts_with("delegate"),
            "unsupported legacy exception instruction: {instruction}"
        );
        if instruction.starts_with("br ")
            || instruction.starts_with("br_if ")
            || instruction.starts_with("br_table ")
        {
            ensure!(
                instruction
                    .split_whitespace()
                    .skip(1)
                    .all(|label| label.starts_with('$')),
                "EH adapter requires named branch targets: {instruction}"
            );
        }
    }
    transform(&wat.lines().collect::<Vec<_>>(), &mut 0)
}

fn name_branches(wat: &str) -> Result<String> {
    let mut stack = Vec::new();
    let mut counter = 0;
    let mut output = String::new();
    for line in wat.lines() {
        let text = line.trim();
        let mut words = text.split_whitespace();
        let op = words.next().unwrap_or("");
        let mut replacement = text.to_string();
        match op {
            "block" | "loop" | "if" | "try" | "try_table" => {
                let existing = words.next().filter(|word| word.starts_with('$'));
                let label = existing.map(str::to_owned).unwrap_or_else(|| {
                    let label = format!("$fs_control_{counter}");
                    counter += 1;
                    label
                });
                if existing.is_none() {
                    replacement = format!("{op} {label}{}", &text[op.len()..]);
                }
                stack.push(label);
            }
            "end" => {
                ensure!(stack.pop().is_some(), "unbalanced end in formatter output");
            }
            "br" | "br_if" | "br_table" => {
                replacement = op.into();
                for target in words {
                    let label = if target.starts_with('$') {
                        target.to_string()
                    } else {
                        let depth: usize = target.parse()?;
                        ensure!(
                            depth < stack.len(),
                            "branch to implicit function label unsupported"
                        );
                        stack[stack.len() - 1 - depth].clone()
                    };
                    replacement.push(' ');
                    replacement.push_str(&label);
                }
            }
            _ => {}
        }
        output.push_str(&line[..line.len() - line.trim_start().len()]);
        output.push_str(&replacement);
        output.push('\n');
    }
    ensure!(
        stack.is_empty(),
        "unclosed control block in formatter output"
    );
    Ok(output)
}

fn transform(lines: &[&str], counter: &mut usize) -> Result<String> {
    let mut output = String::new();
    let mut cursor = 0;
    while cursor < lines.len() {
        let line = lines[cursor];
        if !line.trim().starts_with("try ") {
            output.push_str(line);
            output.push('\n');
            cursor += 1;
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let words: Vec<_> = line.split_whitespace().collect();
        ensure!(words.len() == 2, "typed legacy try unsupported");
        let done = words[1];
        let id = *counter;
        *counter += 1;
        let mut markers = Vec::new();
        let mut end = cursor + 1;
        while end < lines.len() {
            let candidate = lines[end];
            if candidate.len() - candidate.trim_start().len() == indent {
                let text = candidate.trim();
                if text == "end" {
                    break;
                }
                ensure!(
                    text.starts_with("catch ") || text == "catch_all",
                    "unexpected legacy try delimiter: {text}"
                );
                markers.push(end);
            }
            end += 1;
        }
        ensure!(
            end < lines.len() && !markers.is_empty(),
            "unterminated try or try without catches"
        );
        let body = transform(&lines[cursor + 1..markers[0]], counter)?;
        let mut catches = Vec::new();
        for (index, &marker) in markers.iter().enumerate() {
            let tag = lines[marker].trim().strip_prefix("catch ");
            let payload = match tag {
                Some("$JSException") => " (result anyref)",
                Some("$GeneratorReturn") => " (result anyref)",
                Some("$InternalException") => " (result i32)",
                Some("$fs_web_asm_trap") => "",
                None => "",
                Some(tag) => bail!("unknown exception tag {tag}"),
            };
            let next = markers.get(index + 1).copied().unwrap_or(end);
            catches.push((tag, payload, transform(&lines[marker + 1..next], counter)?));
        }
        output.push_str(&format!("block {done}\n"));
        for (index, (_, payload, _)) in catches.iter().enumerate().rev() {
            output.push_str(&format!("block $fs_eh_{id}_{index}{payload}\n"));
        }
        output.push_str("try_table");
        for (index, (tag, _, _)) in catches.iter().enumerate() {
            match tag {
                Some(tag) => output.push_str(&format!(" (catch {tag} $fs_eh_{id}_{index})")),
                None => output.push_str(&format!(" (catch_all $fs_eh_{id}_{index})")),
            }
        }
        output.push('\n');
        output.push_str(&body);
        output.push_str(&format!("br {done}\nend\nunreachable\n"));
        for (_, _, handler) in catches {
            output.push_str("end\n");
            output.push_str(&handler);
            output.push_str(&format!("br {done}\n"));
        }
        output.push_str("end\n");
        cursor = end + 1;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::modernize;
    use wasmtime::{Config, Engine, Instance, Module, Store};

    #[test]
    fn normal_execution_tagged_catches_and_catch_all_preserve_payloads() {
        let input = r#"(module
  (tag $JSException (param anyref))
  (tag $InternalException (param i32))
  (tag $Other)
  (func (export "run") (param $case i32) (result i32)
    (local $result i32)
    try
      local.get $case
      i32.const 1
      i32.eq
      if
        ref.null any
        throw $JSException
      end
      local.get $case
      i32.const 2
      i32.eq
      if
        i32.const 22
        throw $InternalException
      end
      local.get $case
      i32.const 3
      i32.eq
      if
        throw $Other
      end
      i32.const 42
      local.set $result
    catch $JSException
      drop
      i32.const 11
      local.set $result
    catch $InternalException
      local.set $result
    catch_all
      i32.const 33
      local.set $result
    end
    local.get $result
  )
)"#;
        let engine = engine();
        let module = Module::new(&engine, modernize(input).unwrap()).unwrap();
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[]).unwrap();
        let run = instance
            .get_typed_func::<i32, i32>(&mut store, "run")
            .unwrap();
        for (case, expected) in [(0, 42), (1, 11), (2, 22), (3, 33)] {
            assert_eq!(run.call(&mut store, case).unwrap(), expected);
        }
    }

    #[test]
    fn handler_throws_escape_to_outer_try_and_numeric_branches_keep_targets() {
        let input = r#"(module
  (tag $InternalException (param i32))
  (func (export "run") (result i32)
    (local $result i32)
    block $outside
      try
        try
          i32.const 99
          throw $InternalException
        catch $InternalException
          throw $InternalException
        end
      catch $InternalException
        local.set $result
        br 1
      end
      i32.const 0
      local.set $result
    end
    local.get $result
  )
)"#;
        let engine = engine();
        let module = Module::new(&engine, modernize(input).unwrap()).unwrap();
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[]).unwrap();
        let run = instance
            .get_typed_func::<(), i32>(&mut store, "run")
            .unwrap();
        assert_eq!(run.call(&mut store, ()).unwrap(), 99);
    }

    fn engine() -> Engine {
        let mut config = Config::new();
        config.wasm_exceptions(true).wasm_gc(true);
        Engine::new(&config).unwrap()
    }
}
