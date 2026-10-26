// Shared string operations for scripts, REPL cells and HTTP applications.
var __fsStringSlice = __es.string_slice_builtin;
if (__fsStringSlice) {
  String.prototype.slice = function (start, end) {
    if (this === null || this === undefined) throw new TypeError('Invalid slice receiver');
    return __fsStringSlice(this, start, end);
  };
  __es.builtin(String.prototype.slice);
}
if (__es.string_index_of) {
  var __fsStringIndexOf = __es.string_index_of;
  String.prototype.indexOf = function (search, from) {
    if (this === null || this === undefined) throw new TypeError('Invalid indexOf receiver');
    return __fsStringIndexOf(this, search, from);
  };
  __es.builtin(String.prototype.indexOf);
}
// QuickJS retains its engine's native search and split operations.
if (__es.string_split) {
  __fsStringSplit = __es.string_split;
  __es.builtin(String.prototype.split);
}
