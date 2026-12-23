//! TypeScript palette generator with a CLI and optional native Tk window.
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use offscript::sandbox::{Runtime, Sandbox};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

fn plugin() -> Result<Sandbox> {
    Runtime::new()?
        .compile_typescript(include_str!("palette.ts"))?
        .sandbox()
        .build()
}

fn window() -> Result<()> {
    // Only a fixed command, base64 and verified color literals enter Tcl.
    // Decode the plugin's CSS as clipboard data inside the GUI.
    let mut child = Command::new("wish")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("install Tk 8.6 and put wish on PATH")?;
    let run = || -> Result<()> {
        let mut gui = child.stdin.take().context("window input")?;
        gui.write_all(include_bytes!("window.tcl"))?;
        let mut sandbox = plugin()?;
        let requests = BufReader::new(child.stdout.take().context("window output")?);
        for line in requests.lines() {
            let result = sandbox.call("swatch", &Value::String(line?))?;
            let colors = result["colors"].as_array().context("expected colors")?;
            ensure!(colors.len() == 11, "expected eleven stops");
            let mut command = String::from("paint ");
            STANDARD.encode_string(
                result["css"].as_str().context("expected CSS")?,
                &mut command,
            );
            for color in colors {
                let color = color.as_str().context("expected hex")?;
                ensure!(
                    color.len() == 7
                        && color.starts_with('#')
                        && color[1..].bytes().all(|c| c.is_ascii_hexdigit()),
                    "invalid hex"
                );
                command.push(' ');
                command.push_str(color);
            }
            writeln!(gui, "{command}")?;
        }
        Ok(())
    }();
    if run.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    run?;
    ensure!(status.success(), "window exited with {status}");
    Ok(())
}

fn main() -> Result<()> {
    offscript::with_guest_stack(|| {
        let mut args = std::env::args().skip(1);
        let arg = args.next().context("usage: swatch HEX | --window")?;
        ensure!(args.next().is_none(), "expected one color or --window");
        if arg == "--window" {
            return window();
        }
        let result = plugin()?.call("swatch", &Value::String(arg))?;
        print!("{}", result["css"].as_str().context("expected CSS")?);
        Ok(())
    })
}
