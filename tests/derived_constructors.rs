use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

fn run(source: &str, options: JavascriptOptions) -> String {
    let artifact = compile_javascript_with_options(source, options).expect("compile JavaScript");
    execute_javascript(&artifact.wasm).expect("execute JavaScript")
}

fn unoptimized() -> JavascriptOptions {
    JavascriptOptions {
        optimize_bindings: false,
        optimize_numbers: false,
        optimize_additions: false,
        optimize_lookups: false,
        optimize_forwarding: false,
        optimize_constants: false,
        optimize_empty_arguments: false,
        optimize_strings: false,
        optimize_function_tables: false,
        optimize_call_arguments: false,
        optimize_properties: false,
        ..Default::default()
    }
}

fn both_modes(source: &str, expected: &str) {
    for (name, options) in [
        ("default", JavascriptOptions::default()),
        ("unoptimized", unoptimized()),
    ] {
        assert_eq!(run(source, options), expected, "optimizer mode {name}");
    }
}

#[test]
fn default_derived_constructor_forwards_native_error_arguments() {
    both_modes(
        r#"
        function check(value) { if (!value) throw new Error("derived constructor"); }
        class Sub extends TypeError {}
        var value = new Sub("sub");
        check(value.message === "sub");
        check(value instanceof Sub && value instanceof TypeError);
        check(Object.getPrototypeOf(value) === Sub.prototype);
        class RangeSub extends RangeError {}
        var range = new RangeSub("range");
        check(range.message === "range" && range instanceof RangeError);
        class GenericErrorSub extends Error {}
        var generic = new GenericErrorSub("generic");
        check(generic.message === "generic" && generic instanceof Error);
        var callRejected = false;
        try { Sub("call"); } catch (error) { callRejected = error instanceof TypeError; }
        check(callRejected);
        print("native base ok");
        "#,
        "native base ok\n",
    );
}

#[test]
fn default_derived_constructors_forward_once_through_each_level() {
    both_modes(
        r#"
        function check(value) { if (!value) throw new Error("derived constructor"); }
        var trace = "";
        var first = {}, second = {}, third = {};
        function arg(name, value) { trace += name; return value; }
        function Base(a, b, c) {
          this.values = [a, b, c];
          this.target = new.target;
          this.receiver = this;
        }
        class Mid extends Base {}
        class Leaf extends Mid {}
        var leaf = new Leaf(arg("a", first), arg("b", second), arg("c", third));
        check(trace === "abc");
        check(leaf.values[0] === first && leaf.values[1] === second && leaf.values[2] === third);
        check(leaf.target === Leaf && leaf.receiver === leaf);
        check(leaf instanceof Leaf && leaf instanceof Mid && leaf instanceof Base);
        check(Object.getPrototypeOf(Leaf) === Mid && Object.getPrototypeOf(Mid) === Base);

        function BoundBase(value) { this.boundValue = value; this.boundTarget = new.target; }
        var Bound = BoundBase.bind(null);
        Bound.prototype = {};
        class BoundSub extends Bound {}
        var bound = new BoundSub(first);
        check(bound.boundValue === first && bound.boundTarget === BoundSub);
        check(bound instanceof BoundSub && Object.getPrototypeOf(BoundSub) === Bound);

        function RecursiveBase(depth) {
          this.recursiveTarget = new.target;
          if (depth) this.nestedTarget = new RecursiveLeaf(0).recursiveTarget;
        }
        class RecursiveMid extends RecursiveBase {}
        class RecursiveLeaf extends RecursiveMid {}
        var recursive = new RecursiveLeaf(1);
        check(recursive.recursiveTarget === RecursiveLeaf);
        check(recursive.nestedTarget === RecursiveLeaf);
        print("chain ok");
        "#,
        "chain ok\n",
    );
}

#[test]
fn default_derived_constructor_preserves_base_return_and_throw_semantics() {
    both_modes(
        r#"
        function check(value) { if (!value) throw new Error("derived constructor"); }
        function PrimitiveBase() { this.initialized = true; return 17; }
        class PrimitiveSub extends PrimitiveBase {}
        var primitive = new PrimitiveSub();
        check(primitive.initialized && primitive instanceof PrimitiveSub);

        var replacement = { replaced: true };
        var observedTarget;
        function ObjectBase() { observedTarget = new.target; return replacement; }
        class ObjectSub extends ObjectBase {}
        check(new ObjectSub() === replacement && observedTarget === ObjectSub);

        var thrown = {};
        function ThrowingBase() { throw thrown; }
        class ThrowingSub extends ThrowingBase {}
        var caught;
        try { new ThrowingSub(); } catch (error) { caught = error; }
        check(caught === thrown);

        var fieldReplacement = {};
        var fieldSeed = 42;
        function FieldBase() { return fieldReplacement; }
        class FieldSub extends FieldBase { initialized = fieldSeed; }
        check(new FieldSub() === fieldReplacement && fieldReplacement.initialized === 42);
        print("returns and throws ok");
        "#,
        "returns and throws ok\n",
    );
}

#[test]
fn default_derived_constructor_with_null_base_throws_type_error() {
    both_modes(
        r#"
        class NullBase extends null {}
        var isTypeError = false;
        try { new NullBase(); } catch (error) { isTypeError = error instanceof TypeError; }
        if (!isTypeError) throw new Error("null base must fail");
        print("null base ok");
        "#,
        "null base ok\n",
    );
}
