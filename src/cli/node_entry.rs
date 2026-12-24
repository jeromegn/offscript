//! Select the entry protocol before compiling or running any user code. A failed
//! Fetch startup must never retry an initializer with Node filesystem access.
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::SourceType;
use std::{io::Read, path::Path};

pub(super) fn detect(path: &Path, typescript: bool) -> bool {
    read_source(path).is_some_and(|source| inspect(Some(path), &source, typescript))
}

// Keep automatic detection bounded and leave streams to the actual loader.
// Larger programs can still select their protocol explicitly.
fn read_source(path: &Path) -> Option<String> {
    const LIMIT: u64 = 1024 * 1024;
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut source = String::with_capacity(meta.len() as usize);
    std::fs::File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_string(&mut source)
        .ok()?;
    (source.len() <= LIMIT as usize).then_some(source)
}

fn inspect(entry: Option<&Path>, source: &str, typescript: bool) -> bool {
    if !source.contains("listen")
        && !source.contains("startServer")
        && !(entry.is_some() && source.contains("export") && source.contains("from"))
    {
        return false;
    }
    let arena = oxc_allocator::Allocator::default();
    let kind = if typescript {
        SourceType::ts()
    } else {
        SourceType::unambiguous()
    };
    let parsed = oxc_parser::Parser::new(&arena, source, kind)
        .with_options(oxc_parser::ParseOptions {
            skip_trivia: true,
            ..Default::default()
        })
        .parse();
    if !parsed.diagnostics.is_empty() {
        return false;
    }
    let mut scan = Startup::default();
    let mut forward = None;
    for stmt in &parsed.program.body {
        match stmt {
            Statement::ExportDefaultDeclaration(_) => return false,
            Statement::ExportNamedDeclaration(d)
                if d.specifiers.iter().any(|s| s.exported.name() == "default") =>
            {
                return false;
            }
            Statement::ExportFromDeclaration(d) if d.export_kind.is_value() => {
                if forward.replace(&d.source).is_some() {
                    return false;
                }
            }
            Statement::ExportAllDeclaration(d) if d.export_kind.is_value() => {
                if forward.replace(&d.source).is_some() {
                    return false;
                }
            }
            Statement::ImportDeclaration(d)
                if d.import_kind.is_value() && d.specifiers.is_some() =>
            {
                scan.import(&d.source);
            }
            _ => scan.visit_statement(stmt),
        }
    }
    if scan.serve {
        return false;
    }
    if let (Some(path), Some(file)) = (entry, forward) {
        return forwarded(path, file.value.as_str().unwrap_or_default()).unwrap_or(false);
    }
    // Framework bootstraps can delegate the actual listen call to a dependency.
    // Require evidence of HTTP or a deployment port for a generic startServer.
    (scan.listen && (scan.http || scan.package))
        || (scan.start && (scan.http || scan.port && scan.package))
}

// Generated server entries sometimes consist of one local re-export. Inspect
// only that file. Never resolve packages, walk the graph or execute a probe.
fn forwarded(entry: &Path, specifier: &str) -> Option<bool> {
    let relative = Path::new(specifier.strip_prefix("./")?);
    if relative
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    let ts = match relative.extension()?.to_str()? {
        "js" | "mjs" | "cjs" => false,
        "ts" | "mts" | "cts" => true,
        _ => return None,
    };
    let path = entry.parent()?.join(relative);
    Some(inspect(None, &read_source(&path)?, ts))
}

#[derive(Default)]
struct Startup {
    package: bool,
    http: bool,
    listen: bool,
    start: bool,
    port: bool,
    serve: bool,
}

impl Startup {
    fn import(&mut self, source: &StringLiteral<'_>) {
        let Some(name) = source.value.as_str() else {
            return;
        };
        self.http |= matches!(name, "node:http" | "http" | "node:https" | "https");
        self.package |= !name.starts_with(['.', '/', '#'])
            && !name.starts_with("node:")
            && !offscript::node_compat::is_builtin(name);
    }
}

impl<'a> Visit<'a> for Startup {
    // Calls in handlers or unused helpers say nothing about the entry point.
    fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    fn visit_class(&mut self, _: &Class<'a>) {}

    fn visit_static_member_expression(&mut self, expr: &StaticMemberExpression<'a>) {
        self.port |=
            expr.property.name == "PORT" && expr.object.is_specific_member_access("process", "env");
        walk::walk_static_member_expression(self, expr);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Some(source) = call.common_js_require() {
            self.import(source);
        }
        self.serve |= call.callee.is_specific_id("serve");
        self.listen |= call
            .callee
            .get_member_expr()
            .is_some_and(|m| m.static_property_name().is_some_and(|s| s == "listen"));
        self.start |= call.callee.is_specific_id("startServer");
        walk::walk_call_expression(self, call);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_server_bootstrap_calls() {
        for source in [
            "import {createServer} from 'node:http'; createServer(handle).listen(80)",
            "import https from 'node:https'; https.createServer(handle).listen(443)",
            "const http = require('http'); const s = http.createServer(); s.listen(0)",
            "import make from 'web-app'; const app = make(); await app.listen({port: 80})",
            "const {startServer} = require('my-server'); startServer({port: +process.env.PORT}).catch(fail)",
        ] {
            assert!(inspect(None, source, false), "{source}");
        }
        assert!(inspect(
            None,
            "import http from 'node:http'; const port: number = 80; http.createServer().listen(port)",
            true
        ));
    }

    #[test]
    fn keeps_fetch_and_ambiguous_entries_on_the_default_path() {
        for source in [
            "import http from 'node:http'; // s.listen(0)\nconst message = 's.listen(0)'",
            "const msg = \"require('http')\"; obj.listen(0)",
            "import http from 'node:http'; http.createServer()",
            "import {readFile} from 'node:fs'; local.listen()",
            "import http from 'node:http'; function start() { http.createServer().listen(0) }",
            "import http from 'node:http'; const helper = () => http.createServer().listen(0)",
            "import http from 'node:http'; app.listen(0); export default {fetch() {}}",
            "import http from 'node:http'; app.listen(0); export {app as default}",
            "import http from 'node:http'; app.listen(0); serve(handler)",
            "require('http').createServer().listen(",
        ] {
            assert!(!inspect(None, source, false), "{source}");
        }
    }

    #[test]
    fn follows_one_generated_reexport() {
        let root = std::env::temp_dir().join(format!("offscript-entry-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let entry = root.join("index.mjs");
        let wrapper = "export { app as default } from './server.mjs'";
        let chunk = root.join("server.mjs");
        std::fs::write(&chunk, "import http from 'node:http'; export const app = http.createServer(); if (enabled) app.listen(3000)").unwrap();
        std::fs::write(&entry, wrapper).unwrap();
        assert!(detect(&entry, false));
        let select = |flags: &[&str]| {
            let args = flags
                .iter()
                .map(|s| s.to_string())
                .chain([entry.display().to_string()]);
            super::super::Options::parse("serve", args)?.select_server()
        };
        assert!(select(&[]).unwrap().node_compat);
        assert!(!select(&["--fetch"]).unwrap().node_compat);
        assert!(select(&["--node", "--fetch"]).is_err());
        std::fs::write(&chunk, "export const app = {fetch() {}}").unwrap();
        assert!(!detect(&entry, false));
        assert!(select(&["--node"]).unwrap().node_compat);
        std::fs::remove_dir_all(root).unwrap();
    }
}
