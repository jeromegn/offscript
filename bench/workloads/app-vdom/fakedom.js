// A minimal fake DOM: element and text nodes with children arrays, an
// attribute map, an event-listener map, bubbling dispatch, a tiny selector
// matcher and an HTML serializer. Defines FakeDOM {FNode, serialize, dispatchEvent}.
var FakeDOM = (function () {
  'use strict';
  function FNode(tag) {
    this.tag = tag;
    this.text = '';
    this.attrs = {};
    this.children = [];
    this.parent = null;
    this.listeners = {};
    this.props = null;
  }
  FNode.prototype.insertBefore = function (node, ref) {
    if (node.parent) node.parent.removeChild(node);
    var at = ref ? this.children.indexOf(ref) : this.children.length;
    if (at < 0) throw new Error('reference node is not a child');
    this.children.splice(at, 0, node);
    node.parent = this;
    return node;
  };
  FNode.prototype.appendChild = function (node) { return this.insertBefore(node, null); };
  FNode.prototype.removeChild = function (node) {
    var at = this.children.indexOf(node);
    if (at < 0) throw new Error('not a child');
    this.children.splice(at, 1);
    node.parent = null;
    return node;
  };
  FNode.prototype.setAttribute = function (name, value) { this.attrs[name] = String(value); };
  FNode.prototype.removeAttribute = function (name) { delete this.attrs[name]; };
  FNode.prototype.addEventListener = function (type, fn, options) {
    var list = this.listeners[type] || (this.listeners[type] = []);
    list.push({ fn: fn, capture: !!(options && options.capture) });
  };
  FNode.prototype.removeEventListener = function (type, fn) {
    var list = this.listeners[type];
    if (!list) return;
    for (var i = 0; i < list.length; i++) if (list[i].fn === fn) { list.splice(i, 1); return; }
  };
  var selectorCache = {};
  function compileSelector(sel) {
    // compound selector: tag, #id, .class (repeatable), [attr=value]; parsed once and cached
    if (selectorCache[sel]) return selectorCache[sel];
    var re = /([#.]?)([\w-]+)|\[([\w-]+)=([^\]]+)\]/g, m, tests = [];
    while ((m = re.exec(sel)) !== null) {
      if (m[3]) tests.push({ kind: 'attr', name: m[3], value: m[4] });
      else if (m[1] === '#') tests.push({ kind: 'attr', name: 'id', value: m[2] });
      else if (m[1] === '.') tests.push({ kind: 'class', value: ' ' + m[2] + ' ' });
      else tests.push({ kind: 'tag', value: m[2] });
    }
    return (selectorCache[sel] = tests);
  }
  function matchesTests(node, tests) {
    for (var i = 0; i < tests.length; i++) {
      var t = tests[i];
      if (t.kind === 'attr') { if (node.attrs[t.name] !== t.value) return false; }
      else if (t.kind === 'class') { var c = node.attrs['class']; if (!c || (' ' + c + ' ').indexOf(t.value) < 0) return false; }
      else if (node.tag !== t.value) return false;
    }
    return true;
  }
  FNode.prototype.matches = function (sel) { return matchesTests(this, compileSelector(sel)); };
  FNode.prototype.querySelectorAll = function (sel) {
    var tests = compileSelector(sel), out = [];
    (function walk(n) {
      for (var i = 0; i < n.children.length; i++) {
        var c = n.children[i];
        if (c.tag !== '#text') { if (matchesTests(c, tests)) out.push(c); walk(c); }
      }
    })(this);
    return out;
  };
  FNode.prototype.querySelector = function (sel) { return this.querySelectorAll(sel)[0] || null; };
  FNode.prototype.countNodes = function () {
    var n = 1;
    for (var i = 0; i < this.children.length; i++) n += this.children[i].countNodes();
    return n;
  };

var ESC_MAP = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' };
function serialize(node) {
  if (node.tag === '#text') return node.text.replace(/[&<>]/g, function (c) { return ESC_MAP[c]; });
  var s = '<' + node.tag;
  var names = Object.keys(node.attrs);
  for (var i = 0; i < names.length; i++) s += ' ' + names[i] + '="' + node.attrs[names[i]].replace(/[&<>"]/g, function (c) { return ESC_MAP[c]; }) + '"';
  s += '>';
  for (var j = 0; j < node.children.length; j++) s += serialize(node.children[j]);
  return s + '</' + node.tag + '>';
}

// Bubbling dispatch: capture listeners from the root down, then target and
// bubble listeners upward, honouring stopPropagation.
function dispatchEvent(target, evt) {
  var path = [];
  for (var n = target; n; n = n.parent) path.push(n);
  evt.target = target;
  evt.cancelBubble = false;
  var i;
  for (i = path.length - 1; i >= 0 && !evt.cancelBubble; i--) fire(path[i], evt, true);
  if (evt.bubbles === false) return;
  for (i = 0; i < path.length && !evt.cancelBubble; i++) fire(path[i], evt, false);
  function fire(node, e, capturing) {
    var list = node.listeners[e.type];
    if (!list) return;
    var copy = list.slice();
    for (var k = 0; k < copy.length; k++) {
      if (copy[k].capture !== capturing && node !== target) continue;
      e.currentTarget = node;
      copy[k].fn.call(node, e);
    }
  }
}

  return { FNode: FNode, serialize: serialize, dispatchEvent: dispatchEvent };
})();
