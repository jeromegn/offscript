# Assembling text in promoted code

## Guarded rows

A promoted loop can append strings into a private buffer. This saves a
string header and a rope pair per row once the output grows.

```js
function csv(rows) {
  let text = header;
  for (let i = 0; i < rows.length; i++) {
    const row = rows[i];
    if (typeof row === "string") text += row;
  }
  return text;
}
```

The default optimization recognizes this pattern when numeric lowering
stores the accumulator in a pair of locals. It checks that the string test
and addition use the same row, and that the only other read of the
accumulator produces the final result. The first addition uses ordinary
JavaScript conversion if the prefix is a different type.

A builder starts once the text passes 64 units. It copies rows of up to 1,024
one-byte units, including shallow ropes, into chunks of at most 4,096. Longer
or two-byte rows end the current chunk and use the normal concatenation. A
finished buffer is copied to its exact size if more than a third is unused.

## Experimental extensions

`OFFSCRIPT_STRING_OPT=1` also handles some loops that read or reset the
accumulator on another branch. Each such read finishes the buffer and
stores an ordinary string before exposing it to JavaScript. Conversions
happen before the buffer changes.

The compiler looks for an uncaptured local and evidence of text from a
literal, a multi-part join or a string test. It skips loops that read and
append on the same path because each read could copy the buffer.
It considers four accumulators per function and 24 uses of each.

### Closing joins

A join of the form `open + ">" + content + "</" + name + ">"` writes one exact
ASCII array when the content has 32 to 1,024 units and the result exceeds 64.
The normal path makes two rope pairs around two slices. Text is copied once per
enclosing element until it passes the limit.

## Selecting it

Use `OFFSCRIPT_STRING_OPT=0` to disable both paths. Each mode has a separate
compilation cache entry.

The helpers live in the shared runtime. Rebuild the binary and any precompiled
runtime modules after changing them. A unit ignores the switch if its runtime
lacks the helpers. The setting itself does not change the runtime, so one build
serves both sides of a comparison. Whole-program compilation ignores it.

`OFFSCRIPT_STRING_OPT_STATS=1` prints the accumulators and field joins rewritten
in each function as it compiles. Code loaded from a cache prints nothing, and a
rewritten site may never run.
