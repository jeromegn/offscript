use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn array_mutators_skip_descriptors_and_preserve_array_like_setters() {
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(r#"
            function eq(a, b) { if (a !== b) throw new Error(a + ' != ' + b); }
            var descriptor = Object.getOwnPropertyDescriptor, stage = 'push/pop';
            Object.getOwnPropertyDescriptor = function () { throw new Error('descriptor allocation: ' + stage); };
            var items = [1, 2, 3], alias = items;
            eq(items.push(4, 5), 5); eq(items.pop(), 5); eq(items.length, 4);
            stage = 'shift/unshift'; eq(items.shift(), 1); eq(items.unshift(8, 9), 5);
            eq(items.join(','), '8,9,2,3,4');
            stage = 'splice'; eq(items.splice(1, 2, 7).join(','), '9,2');
            eq(items.join(','), '8,7,3,4'); eq(alias, items);
            stage = 'empty'; while (items.length) items.pop();
            eq(items.pop(), undefined); eq(items.push(11), 1); eq(items[1], undefined);
            items.length = 3; eq(items[1], undefined); eq(items[2], undefined);
            eq(items.pop(), undefined); eq(items.length, 2);
            stage = 'array-like'; var target = {0: 'a'}, length = 1, writes = '';
            Object.defineProperty(target, 'length', {
                get: function () { return length; },
                set: function (n) { writes += n + ','; length = n; }
            });
            eq(Array.prototype.push.call(target, 'b', 'c'), 3);
            eq(target[1], 'b'); eq(target[2], 'c'); eq(length, 3);
            eq(Array.prototype.pop.call(target), 'c'); eq(length, 2); eq(writes, '3,2,');
            stage = 'restored'; Object.getOwnPropertyDescriptor = descriptor;
            eq(descriptor(items, 'length').writable, true);
            print('array lengths ok');
        "#, JavascriptOptions { optimize_lookups, ..Default::default() }).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "array lengths ok\n"
        );
    }
}
