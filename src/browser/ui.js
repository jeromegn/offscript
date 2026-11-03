// This guest library implements a small UI SDK, not the standard DOM.
var ui = (function () {
    var byId = new Map(), nodeKey = Symbol("UI node metadata"), wrapperCount = 0, frameCallbacks = [];
    function record(node) {
        var r = node && node[nodeKey];
        if (!r || !r.live) throw new TypeError('Expected a live UI node');
        return r;
    }
    function wrap(id, borrowed, fresh) {
        if (id === 0n) return null;
        if (!fresh) {
            var existing = byId.get(id);
            if (existing) return existing;
        }
        if (wrapperCount >= 4096) throw new RangeError('UI node wrapper limit');
        if (borrowed) __bowser.retain(id);
        var node = {};
        Object.defineProperty(node, nodeKey, {value: {id: id, parent: null, children: [], handlers: {}, live: true}});
        Object.freeze(node);
        byId.set(id, node); wrapperCount += 1;
        return node;
    }
    function detach(node) {
        var r = record(node);
        if (r.parent) {
            var siblings = record(r.parent).children;
            var index = siblings.indexOf(node);
            if (index >= 0) siblings.splice(index, 1);
            r.parent = null;
        }
    }
    function forget(node) {
        var stack = [node];
        while (stack.length) {
            var current = stack.pop(), r = record(current);
            for (var i = 0; i < r.children.length; i++) stack.push(r.children[i]);
            byId.delete(r.id); wrapperCount -= 1;
            r.live = false; r.parent = null; r.children = []; r.handlers = {};
        }
    }
    var root = wrap(__bowser.root(), false, true);
    var api = {
        root: root,
        createElement: function (tag) { return wrap(__bowser.createElement(tag), false, true); },
        createTextNode: function (text) { return wrap(__bowser.createTextNode(text), false, true); },
        appendChild: function (parent, child) {
            __bowser.appendChild(record(parent).id, record(child).id);
            detach(child); record(parent).children.push(child); record(child).parent = parent;
        },
        insertBefore: function (parent, child, before) {
            __bowser.insertBefore(record(parent).id, record(child).id, before ? record(before).id : 0n);
            if (child === before) return;
            detach(child);
            var siblings = record(parent).children;
            var at = before ? siblings.indexOf(before) : siblings.length;
            siblings.splice(at, 0, child); record(child).parent = parent;
        },
        removeChild: function (parent, child) {
            __bowser.removeChild(record(parent).id, record(child).id); detach(child);
        },
        setTextContent: function (node, text) {
            __bowser.setTextContent(record(node).id, text);
            var r = record(node), children = r.children.slice();
            for (var i = 0; i < children.length; i++) record(children[i]).parent = null;
            r.children = [];
        },
        setAttribute: function (node, key, value) { __bowser.setAttribute(record(node).id, key, value); },
        removeAttribute: function (node, key) { __bowser.removeAttribute(record(node).id, key); },
        setStyleProperty: function (node, key, value) { __bowser.setStyleProperty(record(node).id, key, value); },
        removeStyleProperty: function (node, key) { __bowser.removeStyleProperty(record(node).id, key); },
        setControlText: function (node, value) { __bowser.setControlText(record(node).id, value); },
        setControlChecked: function (node, checked) { __bowser.setControlChecked(record(node).id, checked ? 1 : 0); },
        focus: function (node) { __bowser.focus(node ? record(node).id : 0n); },
        scrollTo: function (node, x, y) { __bowser.scrollTo(record(node).id, x, y); },
        capturePointer: function (node, id) { __bowser.capturePointer(record(node).id, id); },
        releasePointer: function (id) { __bowser.releasePointer(id); },
        getBounds: function (node) {
            if (!__bowser.getBounds(record(node).id)) return null;
            return {x: __bowser.rect(0), y: __bowser.rect(1), width: __bowser.rect(2), height: __bowser.rect(3)};
        },
        release: function (node) {
            var r = record(node);
            if (node === root || r.parent || r.children.length) throw new Error('Release a detached leaf; use destroy for a subtree');
            __bowser.release(r.id); forget(node);
        },
        destroy: function (node) {
            var r = record(node);
            if (r.parent || node === root) throw new Error('Detach the subtree before destroying it');
            __bowser.destroy(r.id); forget(node);
        },
        on: function (node, type, handler) {
            var r = record(node); r.handlers[type] = handler;
            return function () { if (r.handlers[type] === handler) delete r.handlers[type]; };
        },
        requestAnimationFrame: function (callback) {
            if (frameCallbacks.length >= 256) throw new RangeError('Pending frame callback limit');
            frameCallbacks.push(callback); __bowser.requestFrame();
        }
    };
    var names = ['', 'click', 'pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'wheel', 'keydown', 'keyup', 'textinput', 'valuechange', 'focuschange', 'resize'];
    __bowserEvent = function (id, kind) {
        var target = wrap(id, true), current = target || root, interested = false;
        // Native input includes pointer motion. Build JS event data only when
        // this target or an ancestor has a handler for this event kind.
        while (current) {
            var listener = record(current);
            if (listener.handlers[names[kind]]) { interested = true; break; }
            current = listener.parent;
        }
        if (!interested) return 0;
        var flags = __bowser.info(5);
        var event = {
            type: names[kind], target: target, currentTarget: null,
            timestamp: __bowser.info(0), x: __bowser.info(1), y: __bowser.info(2),
            deltaX: __bowser.info(3), deltaY: __bowser.info(4),
            width: __bowser.info(3), height: __bowser.info(4),
            pointerId: __bowser.info(6), button: __bowser.info(7), buttons: __bowser.info(8),
            cancelable: !!(flags & 1), checked: !!(flags & 64), focused: !!(flags & 128),
            shiftKey: !!(flags & 2), ctrlKey: !!(flags & 4), altKey: !!(flags & 8), metaKey: !!(flags & 16), repeat: !!(flags & 32),
            value: __bowser.eventText(), code: __bowser.eventCode(), defaultPrevented: false,
            preventDefault: function () { if (this.cancelable) this.defaultPrevented = true; }
        };
        event.key = event.value;
        var current = target || root;
        while (current) {
            var r = record(current); event.currentTarget = current;
            var handler = r.handlers[event.type];
            if (handler) handler(event);
            current = r.parent;
        }
        return event.defaultPrevented ? 1 : 0;
    };
    __bowserFrame = function (time) {
        var callbacks = frameCallbacks; frameCallbacks = [];
        for (var i = 0; i < callbacks.length; i++) callbacks[i](time);
    };
    return Object.freeze(api);
})();
