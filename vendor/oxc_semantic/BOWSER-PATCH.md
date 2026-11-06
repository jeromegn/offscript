Additional frontend changes on top of this worktree's existing compiler-mode
semantic fork (oxc_semantic 0.157.0):

- SemanticBuilder::with_eval_context borrows strictness, super permissions,
  arguments restrictions, and enclosing private names for one build.
- Root strictness is independent of module source type. The super checker
  accepts inherited permission only on reaching the root; ordinary functions
  still terminate the search. Private resolution checks enclosing names after
  local class definitions. Arguments restrictions stop at ordinary functions.
- CallExpression assignment targets are checked for strictness, pattern and
  logical-assignment restrictions, then visited with read reference flags.

See ../oxc_parser/BOWSER-PATCH.md and ../oxc_ast/BOWSER-PATCH.md. Port these checks
when upgrading oxc, and run the isolated source audit as well as execution tests.
