// Shared string operations for scripts, REPL cells and HTTP applications.
var __fsStringSlice = __es.string_slice_builtin;
var __fsStringIndexOf = __es.string_index_of;
// QuickJS retains its engine's native search and split operations.
if (__es.string_split) {
  __fsStringSplit = __es.string_split;
  __es.builtin(String.prototype.split);
}
