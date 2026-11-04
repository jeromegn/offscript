#!/usr/bin/env python3
"""Function-level comparison of two versions of a (minified) JavaScript bundle.

    python3 -I scripts/js-function-diff.py OLD.js NEW.js [--json]

Every function (declarations, expressions, methods, getters and setters, and
arrow functions with block or expression bodies) is reduced to its own tokens:
nested functions are replaced by a placeholder, so a function whose body is
unchanged counts as unchanged even if a closure inside it changed (the
compiler emits each function as its own Wasm function).

For each function of NEW it reports whether OLD has one with
- the same own tokens (exact),
- the same tokens after renaming identifiers consistently within the function
  (`normalized`: re-minification renamed locals, globals or properties), or
- neither (new or edited),
and how many of the exact matches keep their relative order (a longest
increasing subsequence over OLD's positions), weighted by source bytes.
"""

import bisect
import hashlib
import json
import sys
from collections import Counter, defaultdict

KEYWORDS = {
    "break", "case", "catch", "class", "const", "continue", "debugger", "default",
    "delete", "do", "else", "export", "extends", "finally", "for", "function", "if",
    "import", "in", "instanceof", "new", "return", "super", "switch", "this", "throw",
    "try", "typeof", "var", "void", "while", "with", "yield", "let", "static",
    "await", "async", "of", "get", "set", "null", "true", "false", "undefined",
}
REGEX_AFTER_WORDS = {
    "return", "typeof", "case", "do", "else", "in", "instanceof", "new", "delete",
    "void", "throw", "yield", "await", "of",
}
PUNCT = sorted(
    """>>>= ... === !== **= <<= >>= >>> &&= ||= ??= => == != <= >= && || ?? ?. ++ -- += -= *= /= %= &= |= ^= ** << >>
    { } ( ) [ ] ; , < > + - * / % & | ^ ! ~ ? : = . @ #""".split(),
    key=len,
    reverse=True,
)
IDENT_START = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_$\\")
IDENT_PART = IDENT_START | set("0123456789")


def tokenize(src):
    """(kind, text, start) triples; kinds: id, kw, num, str, tpl, re, p."""
    tokens = []
    i, n = 0, len(src)
    stack = []  # '{' for ordinary braces, '`' for template substitutions

    def prev_allows_regex():
        for kind, text, _ in reversed(tokens):
            if kind in ("id", "num", "str", "tpl", "re"):
                return False
            if kind == "kw":
                return text in REGEX_AFTER_WORDS
            return text not in (")", "]")
        return True

    def scan_template(i):
        # i is just after '`' or after the '}' closing a substitution
        start = i
        while i < n:
            c = src[i]
            if c == "\\":
                i += 2
            elif c == "`":
                return i + 1, False, start
            elif c == "$" and i + 1 < n and src[i + 1] == "{":
                return i + 2, True, start
            else:
                i += 1
        return n, False, start

    while i < n:
        c = src[i]
        if c in " \t\r\n  ﻿\xa0":
            i += 1
            continue
        if c == "/" and i + 1 < n and src[i + 1] == "/":
            j = src.find("\n", i)
            i = n if j < 0 else j
            continue
        if c == "/" and i + 1 < n and src[i + 1] == "*":
            j = src.find("*/", i + 2)
            i = n if j < 0 else j + 2
            continue
        start = i
        if c in IDENT_START or ord(c) > 127:
            while i < n and (src[i] in IDENT_PART or ord(src[i]) > 127):
                i += 2 if src[i] == "\\" else 1
            text = src[start:i]
            tokens.append(("kw" if text in KEYWORDS else "id", text, start))
            continue
        if c.isdigit() or (c == "." and i + 1 < n and src[i + 1].isdigit()):
            while i < n and (src[i].isalnum() or src[i] in "._"):
                if src[i] in "eE" and i + 1 < n and src[i + 1] in "+-" and not src[start:i].startswith(("0x", "0X")):
                    i += 2
                    continue
                i += 1
            tokens.append(("num", src[start:i], start))
            continue
        if c in "'\"":
            i += 1
            while i < n and src[i] != c:
                i += 2 if src[i] == "\\" else 1
            i += 1
            tokens.append(("str", src[start:i], start))
            continue
        if c == "`":
            i, open_sub, _ = scan_template(i + 1)
            tokens.append(("tpl", src[start:i], start))
            if open_sub:
                stack.append("`")
            continue
        if c == "}" and stack and stack[-1] == "`":
            stack.pop()
            i, open_sub, _ = scan_template(i + 1)
            tokens.append(("tpl", src[start:i], start))
            if open_sub:
                stack.append("`")
            continue
        if c == "/" and prev_allows_regex():
            i += 1
            in_class = False
            while i < n:
                d = src[i]
                if d == "\\":
                    i += 2
                    continue
                if d == "[":
                    in_class = True
                elif d == "]":
                    in_class = False
                elif d == "/" and not in_class:
                    break
                elif d == "\n":
                    break
                i += 1
            i += 1
            while i < n and src[i] in IDENT_PART:
                i += 1
            tokens.append(("re", src[start:i], start))
            continue
        for p in PUNCT:
            if src.startswith(p, i):
                break
        else:
            p = c
        if p == "{":
            stack.append("{")
        elif p == "}" and stack:
            stack.pop()
        i += len(p)
        tokens.append(("p", p, start))
    return tokens


def match_brackets(tokens):
    pairs = {}
    stack = []
    opens = {"(": ")", "[": "]", "{": "}"}
    for k, (kind, text, _) in enumerate(tokens):
        if kind != "p":
            continue
        if text in opens:
            stack.append(k)
        elif text in (")", "]", "}"):
            if stack:
                pairs[stack.pop()] = k
    return pairs


METHOD_PREFIX = {"{", ",", ";", "}", "static", "get", "set", "async", "*"}
NOT_METHODS = {"if", "for", "while", "switch", "catch", "with", "function", "return", "typeof", "in", "of"}


def find_functions(tokens):
    """(start_token, end_token_inclusive) spans of functions."""
    pairs = match_brackets(tokens)
    back = {v: k for k, v in pairs.items()}
    spans = []
    n = len(tokens)
    for k, (kind, text, _) in enumerate(tokens):
        if kind == "kw" and text == "function":
            j = k + 1
            if j < n and tokens[j][1] == "*":
                j += 1
            if j < n and tokens[j][0] in ("id", "kw") and tokens[j][1] != "(":
                j += 1
            if j < n and tokens[j][1] == "(" and j in pairs:
                b = pairs[j] + 1
                if b < n and tokens[b][1] == "{" and b in pairs:
                    start = k - 1 if k > 0 and tokens[k - 1][1] == "async" else k
                    spans.append((start, pairs[b]))
        elif kind == "p" and text == "=>":
            # parameters
            if k == 0:
                continue
            p = k - 1
            if tokens[p][1] == ")" and p in back:
                start = back[p]
            else:
                start = p
            if start > 0 and tokens[start - 1][1] == "async":
                start -= 1
            b = k + 1
            if b < n and tokens[b][1] == "{" and b in pairs:
                spans.append((start, pairs[b]))
            else:
                depth = 0
                e = b
                while e < n:
                    t = tokens[e]
                    if t[0] == "p":
                        if t[1] in ("(", "[", "{"):
                            depth += 1
                        elif t[1] in (")", "]", "}"):
                            if depth == 0:
                                break
                            depth -= 1
                        elif t[1] in (",", ";") and depth == 0:
                            break
                    elif t[0] == "tpl" and depth == 0 and t[1].endswith("${"):
                        depth += 1
                    e += 1
                spans.append((start, e - 1))
        elif kind == "p" and text == "(" and k in pairs:
            b = pairs[k] + 1
            if not (b < n and tokens[b][1] == "{" and b in pairs):
                continue
            q = k - 1
            if q < 0:
                continue
            name_start = q
            if tokens[q][1] == "]" and q in back:
                name_start = back[q]
            elif tokens[q][0] not in ("id", "kw", "str", "num") or tokens[q][1] in NOT_METHODS:
                continue
            before = name_start - 1
            while before >= 0 and before > name_start - 4 and tokens[before][1] in ("static", "get", "set", "async", "*"):
                before -= 1
            if before < 0 or tokens[before][1] in METHOD_PREFIX:
                start = name_start
                while start - 1 >= 0 and tokens[start - 1][1] in ("static", "get", "set", "async", "*"):
                    start -= 1
                spans.append((start, pairs[b]))
    # keep the outermost span per start and drop duplicates
    spans = sorted(set(spans), key=lambda s: (s[0], -s[1]))
    return spans


def identifier_roles(own):
    """'property', 'local' or 'free' for each identifier token of a function's
    own tokens (None for other tokens). Locals are its parameters and the
    names its var/let/const/function/class/catch declarations bind."""
    roles = [None] * len(own)
    locals_ = set()
    # parameters: identifiers before the body's opening brace (or before =>)
    k = 0
    while k < len(own) and own[k][1] not in ("{", "=>"):
        if own[k][0] == "id":
            locals_.add(own[k][1])
        k += 1
    if k < len(own) and own[k][1] == "{" and k + 1 < len(own):
        # a method's or a function's name is before its parameters; leave it
        pass
    declaring = None
    depth = 0
    for i, (kind, text) in enumerate(own):
        if kind == "p" and text in ("(", "[", "{"):
            depth += 1
        elif kind == "p" and text in (")", "]", "}"):
            depth -= 1
        if kind == "kw" and text in ("var", "let", "const"):
            declaring = depth
            if i + 1 < len(own) and own[i + 1][0] == "id":
                locals_.add(own[i + 1][1])
        elif kind == "kw" and text in ("function", "class", "catch"):
            j = i + 1
            if j < len(own) and own[j][1] == "(":
                j += 1
            if j < len(own) and own[j][0] == "id":
                locals_.add(own[j][1])
        elif declaring is not None and kind == "p" and text == "," and depth == declaring:
            if i + 1 < len(own) and own[i + 1][0] == "id":
                locals_.add(own[i + 1][1])
        elif declaring is not None and kind == "p" and text == ";" and depth == declaring:
            declaring = None
    for i, (kind, text) in enumerate(own):
        if kind != "id":
            continue
        prev = own[i - 1][1] if i > 0 else ""
        nxt = own[i + 1][1] if i + 1 < len(own) else ""
        if prev in (".", "?.") or (nxt == ":" and prev in ("{", ",")) or (nxt == "(" and prev in ("{", "}", ",", ";", "get", "set", "static", "async", "*") and i > 0 and i + 1 < len(own)):
            roles[i] = "property"
        elif text in locals_:
            roles[i] = "local"
        else:
            roles[i] = "free"
    return roles


def function_records(src):
    tokens = tokenize(src)
    spans = find_functions(tokens)
    # nested structure: sort by start, use a stack to find children
    records = []
    stack = []
    children = defaultdict(list)
    for idx, (s, e) in enumerate(spans):
        while stack and spans[stack[-1]][1] < s:
            stack.pop()
        if stack:
            children[stack[-1]].append(idx)
        stack.append(idx)
    for idx, (s, e) in enumerate(spans):
        own = []
        k = s
        kids = iter(children[idx])
        nxt = next(kids, None)
        while k <= e:
            if nxt is not None and spans[nxt][0] == k:
                own.append(("f", "\x00F"))
                k = spans[nxt][1] + 1
                nxt = next(kids, None)
                continue
            own.append((tokens[k][0], tokens[k][1]))
            k += 1
        exact = hashlib.sha1("\x01".join(t for _, t in own).encode("utf-8", "surrogatepass")).hexdigest()
        roles = identifier_roles(own)
        keys = {}
        for level, renamed in (("local", {"local"}), ("free", {"local", "free"}), ("normalized", {"local", "free", "property"})):
            names = {}
            norm = []
            for (kind, text), role in zip(own, roles):
                if kind == "id" and role in renamed:
                    norm.append(names.setdefault((role, text), "$%d" % len(names)))
                else:
                    norm.append(text)
            keys[level] = hashlib.sha1("\x01".join(norm).encode("utf-8", "surrogatepass")).hexdigest()
        start_byte = tokens[s][2]
        end_byte = tokens[e][2] + len(tokens[e][1])
        own_bytes = (end_byte - start_byte) - sum(
            tokens[spans[c][1]][2] + len(tokens[spans[c][1]][1]) - tokens[spans[c][0]][2] for c in children[idx]
        )
        records.append({"exact": exact, **keys, "bytes": own_bytes, "tokens": len(own), "start": start_byte})
    return records, len(tokens)


def lis_weight(seq):
    """Weight of a heaviest increasing subsequence approximated by the longest one."""
    tails = []
    tail_idx = []
    prev = [-1] * len(seq)
    for i, (x, _) in enumerate(seq):
        j = bisect.bisect_left(tails, x)
        if j == len(tails):
            tails.append(x)
            tail_idx.append(i)
        else:
            tails[j] = x
            tail_idx[j] = i
        prev[i] = tail_idx[j - 1] if j > 0 else -1
    total = 0
    count = 0
    i = tail_idx[-1] if tail_idx else -1
    while i >= 0:
        total += seq[i][1]
        count += 1
        i = prev[i]
    return count, total


def compare(old_src, new_src):
    old, old_tokens = function_records(old_src)
    new, new_tokens = function_records(new_src)
    levels = ("exact", "local", "free", "normalized")
    available = {level: Counter(r[level] for r in old) for level in levels}
    old_exact = defaultdict(list)
    for i, r in enumerate(old):
        old_exact[r["exact"]].append(i)
    used = Counter()
    stats = Counter()
    order = []
    for r in new:
        stats["functions"] += 1
        stats["bytes"] += r["bytes"]
        for level in levels:
            if available[level][r[level]] > 0:
                available[level][r[level]] -= 1
                stats[level] += 1
                stats[level + "_bytes"] += r["bytes"]
                if level == "exact":
                    pos = old_exact[r["exact"]][used[r["exact"]]]
                    used[r["exact"]] += 1
                    order.append((pos, r["bytes"]))
                # a function matched at a finer level is not counted again
                for coarser in levels[levels.index(level) + 1:]:
                    available[coarser][r[coarser]] -= 1
                break
        else:
            stats["other"] += 1
            stats["other_bytes"] += r["bytes"]
    in_order, _ = lis_weight(order)
    stats["exact_in_order"] = in_order
    stats["old_functions"] = len(old)
    stats["old_bytes"] = len(old_src)
    stats["new_bytes"] = len(new_src)
    stats["old_tokens"] = old_tokens
    stats["new_tokens"] = new_tokens
    for key in levels + ("other",):
        stats.setdefault(key, 0)
        stats.setdefault(key + "_bytes", 0)
    return dict(stats)


def main(argv):
    as_json = "--json" in argv
    paths = [a for a in argv if not a.startswith("--")]
    if len(paths) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    with open(paths[0], encoding="utf-8", errors="surrogatepass") as f:
        old_src = f.read()
    with open(paths[1], encoding="utf-8", errors="surrogatepass") as f:
        new_src = f.read()
    s = compare(old_src, new_src)
    if as_json:
        print(json.dumps(s, sort_keys=True))
        return 0
    f = s["functions"]
    b = s["bytes"]
    pct = lambda x, t: 100.0 * x / t if t else 0.0
    print(f"old: {s['old_functions']} functions, {s['old_bytes']} bytes; new: {f} functions, {s['new_bytes']} bytes")
    for key, label in (("exact", "exact"), ("local", "locals renamed"), ("free", "+ free variables renamed"), ("normalized", "+ properties renamed"), ("other", "new or edited")):
        print(f"{label:26} {s[key]:6} ({pct(s[key], f):5.1f}%), own bytes {pct(s[key + '_bytes'], b):5.1f}%")
    print(f"exact matches in the same relative order: {s['exact_in_order']} ({pct(s['exact_in_order'], s['exact']):5.1f}%)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
