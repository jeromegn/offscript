// app-proxy: the Proxy patterns frameworks use. A reactive store (get/set/has/
// deleteProperty/ownKeys traps, WeakMap -> Map -> Set dependency tracking and
// effects that re-run when state changes), a validating model, a default-value
// dictionary, an array wrapper that intercepts push/splice, and revocable proxies.
var __bench = (function () {
  var hasOwn = Object.prototype.hasOwnProperty;

  // ---- reactive store
  var targetMap = new WeakMap(), proxies = new WeakMap(), activeEffect = null, triggers = 0;
  function track(target, key) {
    if (!activeEffect) return;
    var deps = targetMap.get(target);
    if (!deps) targetMap.set(target, deps = new Map());
    var set = deps.get(key);
    if (!set) deps.set(key, set = new Set());
    set.add(activeEffect);
  }
  function trigger(target, key) {
    var deps = targetMap.get(target), set = deps && deps.get(key);
    if (set) new Set(set).forEach(function (fx) { if (fx !== activeEffect) { triggers++; fx(); } });
  }
  function reactive(obj) {
    if (obj === null || typeof obj !== 'object') return obj;
    var existing = proxies.get(obj);
    if (existing) return existing;
    var p = new Proxy(obj, {
      get: function (t, k, r) { var v = Reflect.get(t, k, r); track(t, k); return typeof v === 'object' && v !== null ? reactive(v) : v; },
      set: function (t, k, v, r) { var had = hasOwn.call(t, k), old = t[k], ok = Reflect.set(t, k, v, r); if (!had || old !== v) trigger(t, k); return ok; },
      has: function (t, k) { track(t, k); return Reflect.has(t, k); },
      deleteProperty: function (t, k) { var had = hasOwn.call(t, k), ok = Reflect.deleteProperty(t, k); if (had) trigger(t, k); return ok; },
      ownKeys: function (t) { track(t, '\0keys'); return Reflect.ownKeys(t); }
    });
    proxies.set(obj, p);
    return p;
  }
  function effect(fn) {
    var run = function () { var prev = activeEffect; activeEffect = run; try { return fn(); } finally { activeEffect = prev; } };
    run();
    return run;
  }
  function computed(getter) {
    var value;
    effect(function () { value = getter(); });
    return { get value() { return value; } };
  }

  // ---- validating model
  var schema = { name: v => typeof v === 'string' && v.length > 0, age: v => Number.isInteger(v) && v >= 0 && v < 150, email: v => /^[^@\s]+@[^@\s]+$/.test(v) };
  function validated(target) {
    var errors = [];
    var p = new Proxy(target, {
      set: function (t, k, v) {
        var check = schema[k];
        if (check && !check(v)) { errors.push(k + ':' + String(v)); return false; }
        t[k] = v;
        return true;
      },
      get: function (t, k, r) { return k === '$errors' ? errors : Reflect.get(t, k, r); }
    });
    return p;
  }

  // ---- default dictionary and negative-index array
  function defaultDict(factory) {
    return new Proxy({}, { get: function (t, k) { if (typeof k === 'symbol') return undefined; if (!(k in t)) t[k] = factory(k); return t[k]; } });
  }
  function negArray(arr) {
    return new Proxy(arr, { get: function (t, k, r) { var n = typeof k === 'string' && k !== '' ? +k : NaN; return Reflect.get(t, n < 0 ? String(t.length + n) : k, r); } });
  }
  // ---- array wrapper intercepting mutators
  function observedArray(arr, onChange) {
    var methods = { push: 1, pop: 1, splice: 1, shift: 1, unshift: 1, sort: 1, reverse: 1 };
    return new Proxy(arr, {
      get: function (t, k, r) {
        var v = Reflect.get(t, k, r);
        if (typeof v === 'function' && methods[k]) return function () { var res = v.apply(t, arguments); onChange(k, arguments.length); return res; };
        return v;
      }
    });
  }

  return {
    run: function () {
      var out = {}, i;
      // 1. reactive store
      triggers = 0;
      var state = reactive({ count: 0, user: { name: 'ann', tags: [] }, items: {}, flags: { a: false } }), views = {}, renders = 0;
      effect(function () { views.count = 'count=' + state.count; renders++; });
      effect(function () { views.name = state.user.name.toUpperCase() + state.user.tags.length; renders++; });
      effect(function () { var n = 0; for (var key in state.items) n += state.items[key]; views.sum = n; renders++; });
      effect(function () { views.flag = 'a' in state.flags && state.flags.a; renders++; });
      var doubled = computed(function () { return state.count * 2; });
      for (i = 0; i < 3500; i++) {
        state.count++;
        if (i % 4 === 0) state.items['i' + (i % 40)] = i;
        if (i % 9 === 0) delete state.items['i' + ((i * 3) % 40)];
        if (i % 25 === 0) state.user.tags.push('t' + i);
        if (i % 60 === 0) state.user.name = 'ann' + i;
        if (i % 100 === 0) state.flags.a = !state.flags.a;
      }
      out.reactive = [renders, triggers, views.count, views.name, views.sum, views.flag, Object.keys(state.items).join('+'), JSON.stringify(state.user.tags).length, doubled.value].join(',');

      // 2. validating model
      var model = validated({ name: 'x', age: 1, email: 'a@b' }), accepted = 0;
      for (i = 0; i < 6000; i++) {
        if (Reflect.set(model, 'age', i % 200 - 10)) accepted++;
        if (Reflect.set(model, 'name', i % 17 === 0 ? '' : 'user' + i)) accepted++;
        if (Reflect.set(model, 'email', i % 5 === 0 ? 'bad email' : 'u' + i + '@x.test')) accepted++;
      }
      out.validated = [accepted, model.$errors.length, model.$errors.slice(0, 3).join('|'), model.age, model.name, model.email].join(',');

      // 3. default dictionary and negative indices
      var groups = defaultDict(function () { return []; }), sums = defaultDict(function () { return { n: 0 }; });
      for (i = 0; i < 7000; i++) { groups['g' + (i % 23)].push(i); sums['s' + (i % 7)].n += i % 10; }
      var arr = negArray([10, 20, 30, 40, 50]), neg = 0;
      for (i = 0; i < 7000; i++) neg += arr[-1 - (i % 5)] + arr[i % 5];
      out.defaults = [Object.keys(groups).length, groups.g3.length, JSON.stringify(sums.s2), neg, groups.never.length].join(',');

      // 4. observed arrays
      var changes = {}, list = observedArray([], function (m, n) { changes[m] = (changes[m] || 0) + n; });
      for (i = 0; i < 3500; i++) { list.push(i * 7 % 101); if (i % 10 === 0) list.splice(1, 1); if (i % 100 === 0) list.sort(function (a, b) { return a - b; }); if (i % 250 === 0) list.reverse(); }
      out.observed = [list.length, JSON.stringify(changes), list[0], list[list.length - 1]].join(',');

      // 5. revocable proxies
      var handles = [], total = 0, revokedErrors = 0;
      for (i = 0; i < 1000; i++) handles.push(Proxy.revocable({ v: i }, { get: function (t, k) { return k === 'v' ? t.v + 1 : undefined; } }));
      for (i = 0; i < handles.length; i++) total += handles[i].proxy.v;
      for (i = 0; i < handles.length; i += 2) handles[i].revoke();
      for (i = 0; i < handles.length; i++) { try { total += handles[i].proxy.v; } catch (e) { revokedErrors += e instanceof TypeError ? 1 : 1000; } }
      out.revocable = total + ',' + revokedErrors;
      return out;
    },
    check: function (o) { return [o.reactive, o.validated, o.defaults, o.observed, o.revocable].join('|'); }
  };
})();
