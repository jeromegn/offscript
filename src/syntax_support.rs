//! Capability checks over validated oxc syntax. Frontend early errors remain
//! separate from reporting unsupported native lowering.
#[path = "syntax_support/oxc.rs"]
mod oxc;
pub(crate) use oxc::{check as check_oxc, check_module as check_module_oxc, may_tag_templates, uses_async_iteration as uses_async_iteration_oxc};

#[cfg(test)]
mod tests {
    use super::check_oxc;

    fn parses(source: &str) -> bool {
        crate::early_errors::validate(source, false, Default::default()).is_ok()
    }

    #[test]
    fn hashbang_comment_only_at_start_of_source() {
        assert!(parses("#!Comment Here\nvar x;"));
        assert!(!parses(" #!Comment Here\nvar x;"));
        assert!(!parses("\n#!Comment Here\nvar x;"));
        assert!(!parses("/* c */ #!Comment Here\nvar x;"));
    }

    #[test]
    fn rest_property_cannot_be_followed_by_a_comma_in_a_pattern() {
        assert!(!parses("var rest; 0, {...rest,} = {};"));
        assert!(!parses("var rest; for ({...rest,} in [{}]) ;"));
        assert!(!parses("var rest; for ({...rest,} of [{}]) ;"));
        // Valid in an object literal, and only the final comma matters.
        assert!(parses("var rest; ({...rest,});"));
        assert!(parses("var a, b; ({...a, b,});"));
        assert!(parses("var a, b; ({b, ...a} = {});"));
    }

    #[test]
    fn for_of_using_declaration_conflicts_with_var_in_body() {
        assert!(!parses("function f() { for (using x of []) { var x; } }"));
        assert!(!parses("async function f() { for (await using x of []) { var x; } }"));
        assert!(parses("function f() { for (using x of []) { let y; } }"));
    }

    #[test]
    fn nested_class_method_does_not_inherit_constructor_this_state() {
        let source = "class Base {} class Outer extends Base { constructor() { class Inner { method() { delete super.value; } } } }";
        let arena = oxc_allocator::Allocator::default();
        let program = crate::early_errors::checked(&arena, source, false, Default::default()).unwrap();
        check_oxc(&program, false).unwrap();
    }
}
