/* Shared TypeScript and JavaScript colouring for the docs and playground. */
const highlightSource = (function () {
  'use strict';

  function words(list) {
    var o = Object.create(null);
    list.split(' ').forEach(function (w) { o[w] = true; });
    return o;
  }
  var KEYWORD = words('await break case catch class const continue debugger default delete do else enum export extends finally for function if import in instanceof let new return super switch this throw try typeof var while with yield');
  /* Words that are keywords only in some positions: coloured when a space
     and then the start of an operand follow (type X, x as T, for … of xs). */
  var SOFT = words('abstract as asserts async declare from get implements infer interface is keyof namespace of override private protected public readonly satisfies set static type unique');
  var TYPE = words('any bigint boolean never number object string symbol unknown void');
  var LITERAL = words('true false null undefined NaN Infinity');
  var IDENT = /[A-Za-z_$][\w$]*/y;
  var NUMBER = /0[xXoObB][\da-fA-F_]+n?|(?:\d[\d_]*\.?[\d_]*|\.\d[\d_]*)(?:[eE][+-]?\d+)?n?/y;
  var OPERAND = /[ \t]+[A-Za-z_$\{\[\'"`(*<]/y;

  /* Calls emit(cls, start, end) for each coloured run, in source order.
     Everything between runs is plain. Never throws on unfinished code. */
  function tokenize(s, emit) {
    var n = s.length;
    var i = 0;
    var tpl = [];        /* brace depth inside each open ${ … } */
    var value = false;   /* previous token ends an operand: "/" divides */
    var dot = false;     /* previous token is ".": a property name follows */
    var c, d, j, w, cls, wasDot;

    /* Template text from `from` to the closing backtick or the next ${. */
    function template(start, from) {
      var k = from;
      while (k < n) {
        var ch = s.charCodeAt(k);
        if (ch === 92) { k += 2; continue; }
        if (ch === 96) { emit('s', start, k + 1); value = true; return k + 1; }
        if (ch === 36 && s.charCodeAt(k + 1) === 123) {
          emit('s', start, k);
          tpl.push(0);
          value = false;
          return k + 2;
        }
        k++;
      }
      emit('s', start, n);
      return n;
    }
    function regexEnd(from) {
      var k = from + 1;
      var inClass = false;
      while (k < n) {
        var ch = s.charCodeAt(k);
        if (ch === 10) return 0;
        if (ch === 92) { k += 2; continue; }
        if (ch === 91) inClass = true;
        else if (ch === 93) inClass = false;
        else if (ch === 47 && !inClass) {
          k++;
          while (k < n && (s.charCodeAt(k) | 32) >= 97 && (s.charCodeAt(k) | 32) <= 122) k++;
          return k;
        }
        k++;
      }
      return 0;
    }

    while (i < n) {
      c = s.charCodeAt(i);
      if (c === 32 || c === 10 || c === 9 || c === 13) { i++; continue; }
      wasDot = dot;
      dot = false;
      if (c === 47) {
        d = s.charCodeAt(i + 1);
        if (d === 47) {
          j = s.indexOf('\n', i);
          if (j < 0) j = n;
          emit('c', i, j);
          i = j;
          dot = wasDot;
          continue;
        }
        if (d === 42) {
          j = s.indexOf('*/', i + 2);
          j = j < 0 ? n : j + 2;
          emit('c', i, j);
          i = j;
          dot = wasDot;
          continue;
        }
        j = value ? 0 : regexEnd(i);
        if (j) { emit('s', i, j); i = j; value = true; continue; }
        i++;
        value = false;
      } else if (c === 34 || c === 39) {
        j = i + 1;
        while (j < n) {
          d = s.charCodeAt(j);
          if (d === 92) { j += 2; continue; }
          if (d === c) { j++; break; }
          if (d === 10) break;
          j++;
        }
        if (j > n) j = n;
        emit('s', i, j);
        i = j;
        value = true;
      } else if (c === 96) {
        i = template(i, i + 1);
      } else if (c === 123) {
        if (tpl.length) tpl[tpl.length - 1]++;
        i++;
        value = false;
      } else if (c === 125) {
        if (tpl.length && tpl[tpl.length - 1] === 0) {
          tpl.pop();
          i = template(i + 1, i + 1);
        } else {
          if (tpl.length) tpl[tpl.length - 1]--;
          i++;
          value = false;
        }
      } else if ((c >= 48 && c <= 57) || (c === 46 && s.charCodeAt(i + 1) >= 48 && s.charCodeAt(i + 1) <= 57)) {
        NUMBER.lastIndex = i;
        NUMBER.exec(s);
        j = NUMBER.lastIndex > i ? NUMBER.lastIndex : i + 1;
        emit('n', i, j);
        i = j;
        value = true;
      } else if ((c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c === 95 || c === 36) {
        IDENT.lastIndex = i;
        IDENT.exec(s);
        j = IDENT.lastIndex;
        cls = '';
        value = true;
        if (!wasDot && j - i <= 11) {
          w = s.slice(i, j);
          if (KEYWORD[w]) {
            cls = 'k';
            value = w === 'this' || w === 'super';
          } else if (SOFT[w]) {
            OPERAND.lastIndex = j;
            if (OPERAND.test(s)) { cls = 'k'; value = false; }
          } else if (LITERAL[w]) {
            cls = 'n';
          } else if (TYPE[w]) {
            cls = 't';
          }
        }
        if (!cls && !wasDot && c >= 65 && c <= 90) cls = 't';
        if (cls) emit(cls, i, j);
        i = j;
      } else {
        i++;
        dot = c === 46;
        value = c === 41 || c === 93;
      }
    }
  }

  // Static examples use a small set of token patterns. The editable TypeScript
  // pane keeps its scanner for incomplete expressions and nested templates.
  const grammars = {
    rust: /(?<c>\/\/[^\n]*|\/\*[\s\S]*?\*\/)|(?<s>"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])')|(?<k>\b(?:as|async|await|const|crate|dyn|else|enum|fn|for|if|impl|in|let|match|mod|move|mut|pub|ref|return|self|static|struct|super|trait|type|unsafe|use|where|while)\b|\b\w+!)|(?<t>\b(?:[A-Z]\w*|usize|isize|bool|str|[uif]\d+)\b)|(?<n>\b(?:true|false|\d[\d_]*)\b)/g,
    toml: /(?<c>#[^\n]*)|(?<s>"[^"\n]*"|'[^'\n]*')|(?<k>\[[^\]\n]+\])|(?<t>[\w.-]+(?=\s*=))|(?<n>\b(?:true|false|\d+)\b)/g,
    shell: /(?<c>#[^\n]*|^\$ )|(?<s>"(?:\\.|[^"\\])*"|'[^']*'|https?:\/\/[^\s"']+)|(?<t>\$[\w]+|\b\w+(?==)|(?<!\S)--?[\w-]+)|(?<k>^[\w./-]+|\b(?:offscript|npm|sh|time|curl|tar|make|git|cargo|python3|docker|rustup|export|exit|trap|cd|sudo|mkdir|cp|rm)\b|&&|\|)|(?<n>\b\d+\b)/gm,
    docker: /(?<c>#[^\n]*)|(?<k>^[A-Z]+)|(?<s>"[^"\n]*")|(?<n>\b\d+\b)/gm,
    output: /(?<s>"(?:\\.|[^"\\])*")|(?<k>^HTTP\/[\d.]+|^error:|^[\w-]+(?=: ))|(?<n>\b(?:\d+(?:\.\d+)?|true|false|null)\b)/gm
  };

  function grammar(label) {
    if (label === 'Rust' || label.endsWith('.rs')) return grammars.rust;
    if (label.endsWith('.toml')) return grammars.toml;
    if (label === 'Shell' || label === 'Second terminal') return grammars.shell;
    if (label === 'Dockerfile') return grammars.docker;
    if (label === 'Output') return grammars.output;
    return null; // JavaScript, TypeScript and JSON
  }

  return function (element, src, suffix = '', label = '') {
    const frag = document.createDocumentFragment();
    let at = 0;
    function emit(cls, start, end) {
      if (end <= start) return;
      if (start > at) frag.append(src.slice(at, start));
      const span = document.createElement('span');
      span.className = cls;
      span.textContent = src.slice(start, end);
      frag.append(span);
      at = end;
    }
    const pattern = grammar(label);
    if (pattern) {
      for (const match of src.matchAll(pattern)) {
        const type = Object.keys(match.groups).find(key => match.groups[key] !== undefined);
        emit(type, match.index, match.index + match[0].length);
      }
    } else tokenize(src, emit);
    frag.append(src.slice(at) + suffix);
    element.replaceChildren(frag);
  };
})();
