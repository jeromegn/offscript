//! Name resolution through object environment records: `with` statements
//! and host-supplied object scopes (docs/with-statement.md).
use tarnik_ast::WatModule;

/// The runtime functions that resolve names through object environments.
/// Only programs that contain `with` carry them.
pub const RUNTIME_PREFIX: &str = "fs_with_";

/// Remove the object environment runtime from a module none of whose code
/// can run inside `with`, before anything is translated into it.
pub fn strip(module: &mut WatModule) {
    module.retain_functions(|function| !function.name.starts_with(RUNTIME_PREFIX));
}
