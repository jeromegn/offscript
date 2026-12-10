//! Engine, compiler and runtime integration tests, linked as one binary.
//!
//! Each module was formerly its own `tests/*.rs` binary. Add new Rust tests
//! as modules here (or prefer `tests/js/`) instead of new top-level files.

#[path = "suite/addition_pairs.rs"]
mod addition_pairs;
#[path = "suite/annex_b_escape.rs"]
mod annex_b_escape;
#[path = "suite/annex_b_html_comments.rs"]
mod annex_b_html_comments;
#[path = "suite/annexb_call_assignment.rs"]
mod annexb_call_assignment;
#[path = "suite/apply.rs"]
mod apply;
#[path = "suite/arguments_callee.rs"]
mod arguments_callee;
#[path = "suite/arguments_iterator.rs"]
mod arguments_iterator;
#[path = "suite/arguments_storage.rs"]
mod arguments_storage;
#[path = "suite/array_at.rs"]
mod array_at;
#[path = "suite/array_constructor_identity.rs"]
mod array_constructor_identity;
#[path = "suite/array_copy_within.rs"]
mod array_copy_within;
#[path = "suite/array_copying.rs"]
mod array_copying;
#[path = "suite/array_enumeration.rs"]
mod array_enumeration;
#[path = "suite/array_every.rs"]
mod array_every;
#[path = "suite/array_find_last.rs"]
mod array_find_last;
#[path = "suite/array_flat.rs"]
mod array_flat;
#[path = "suite/array_flat_map.rs"]
mod array_flat_map;
#[path = "suite/array_from_async.rs"]
mod array_from_async;
#[path = "suite/array_from_construct.rs"]
mod array_from_construct;
#[path = "suite/array_includes.rs"]
mod array_includes;
#[path = "suite/array_index_descriptors.rs"]
mod array_index_descriptors;
#[path = "suite/array_index_of.rs"]
mod array_index_of;
#[path = "suite/array_is_array.rs"]
mod array_is_array;
#[path = "suite/array_iterator.rs"]
mod array_iterator;
#[path = "suite/array_last_index_of.rs"]
mod array_last_index_of;
#[path = "suite/array_length.rs"]
mod array_length;
#[path = "suite/array_length_conformance.rs"]
mod array_length_conformance;
#[path = "suite/array_of.rs"]
mod array_of;
#[path = "suite/array_pattern_defaults.rs"]
mod array_pattern_defaults;
#[path = "suite/array_pattern_iterator.rs"]
mod array_pattern_iterator;
#[path = "suite/array_to_locale_string.rs"]
mod array_to_locale_string;
#[path = "suite/array_to_reversed.rs"]
mod array_to_reversed;
#[path = "suite/array_to_sorted.rs"]
mod array_to_sorted;
#[path = "suite/array_to_spliced.rs"]
mod array_to_spliced;
#[path = "suite/arraybuffer_detachment.rs"]
mod arraybuffer_detachment;
#[path = "suite/arraybuffer_foundation.rs"]
mod arraybuffer_foundation;
#[path = "suite/arraybuffer_slice.rs"]
mod arraybuffer_slice;
#[path = "suite/arrow_arguments.rs"]
mod arrow_arguments;
#[path = "suite/async_await_intrinsics.rs"]
mod async_await_intrinsics;
#[path = "suite/async_disposable_stack.rs"]
mod async_disposable_stack;
#[path = "suite/bigint_abstract_equality.rs"]
mod bigint_abstract_equality;
#[path = "suite/bigint_addition.rs"]
mod bigint_addition;
#[path = "suite/bigint_as_n.rs"]
mod bigint_as_n;
#[path = "suite/bigint_bitwise.rs"]
mod bigint_bitwise;
#[path = "suite/bigint_boxing.rs"]
mod bigint_boxing;
#[path = "suite/bigint_division.rs"]
mod bigint_division;
#[path = "suite/bigint_equality.rs"]
mod bigint_equality;
#[path = "suite/bigint_number_comparison.rs"]
mod bigint_number_comparison;
#[path = "suite/bigint_relational_comparison.rs"]
mod bigint_relational_comparison;
#[path = "suite/bigint_string_relational_comparison.rs"]
mod bigint_string_relational_comparison;
#[path = "suite/bigint_submul.rs"]
mod bigint_submul;
#[path = "suite/bigint_truthiness.rs"]
mod bigint_truthiness;
#[path = "suite/binding_extensions.rs"]
mod binding_extensions;
#[path = "suite/binding_resolver.rs"]
mod binding_resolver;
#[path = "suite/bitwise.rs"]
mod bitwise;
#[path = "suite/block_environments.rs"]
mod block_environments;
#[path = "suite/block_tdz.rs"]
mod block_tdz;
#[path = "suite/boolean_primitive_prototype.rs"]
mod boolean_primitive_prototype;
#[path = "suite/boolean_wrappers.rs"]
mod boolean_wrappers;
#[path = "suite/bound_construction.rs"]
mod bound_construction;
#[path = "suite/buffers.rs"]
mod buffers;
#[path = "suite/calls.rs"]
mod calls;
#[path = "suite/class_computed_field_names.rs"]
mod class_computed_field_names;
#[path = "suite/classic_loop_lexical.rs"]
mod classic_loop_lexical;
#[path = "suite/collection_iterator_brand.rs"]
mod collection_iterator_brand;
#[path = "suite/collections.rs"]
mod collections;
#[path = "suite/collections_prototype_safety.rs"]
mod collections_prototype_safety;
#[path = "suite/completions.rs"]
mod completions;
#[path = "suite/computed_class_methods.rs"]
mod computed_class_methods;
#[path = "suite/computed_object_properties.rs"]
mod computed_object_properties;
#[path = "suite/computed_property_read.rs"]
mod computed_property_read;
#[path = "suite/conformance.rs"]
mod conformance;
#[path = "suite/constant_numbers.rs"]
mod constant_numbers;
#[path = "suite/constructor_guard.rs"]
mod constructor_guard;
#[path = "suite/dataview_bigint.rs"]
mod dataview_bigint;
#[path = "suite/dataview_float.rs"]
mod dataview_float;
#[path = "suite/dataview_float16.rs"]
mod dataview_float16;
#[path = "suite/dataview_multibyte.rs"]
mod dataview_multibyte;
#[path = "suite/date_constructor.rs"]
mod date_constructor;
#[path = "suite/date_get_timezone_offset.rs"]
mod date_get_timezone_offset;
#[path = "suite/date_get_year.rs"]
mod date_get_year;
#[path = "suite/date_parse.rs"]
mod date_parse;
#[path = "suite/date_set_date.rs"]
mod date_set_date;
#[path = "suite/date_set_full_year.rs"]
mod date_set_full_year;
#[path = "suite/date_set_milliseconds.rs"]
mod date_set_milliseconds;
#[path = "suite/date_set_minutes.rs"]
mod date_set_minutes;
#[path = "suite/date_set_month.rs"]
mod date_set_month;
#[path = "suite/date_set_seconds.rs"]
mod date_set_seconds;
#[path = "suite/date_set_time.rs"]
mod date_set_time;
#[path = "suite/date_string_methods.rs"]
mod date_string_methods;
#[path = "suite/date_to_iso_string.rs"]
mod date_to_iso_string;
#[path = "suite/date_to_json.rs"]
mod date_to_json;
#[path = "suite/date_to_primitive.rs"]
mod date_to_primitive;
#[path = "suite/date_utc.rs"]
mod date_utc;
#[path = "suite/date_utc_getters.rs"]
mod date_utc_getters;
#[path = "suite/debugger_statement.rs"]
mod debugger_statement;
#[path = "suite/delete_identifier.rs"]
mod delete_identifier;
#[path = "suite/delete_super_property.rs"]
mod delete_super_property;
#[path = "suite/deno.rs"]
mod deno;
#[path = "suite/derived_constructors.rs"]
mod derived_constructors;
#[path = "suite/derived_super.rs"]
mod derived_super;
#[path = "suite/disposable_stack.rs"]
mod disposable_stack;
#[path = "suite/empty_arguments.rs"]
mod empty_arguments;
#[path = "suite/error_cause.rs"]
mod error_cause;
#[path = "suite/error_is_error.rs"]
mod error_is_error;
#[path = "suite/error_to_string.rs"]
mod error_to_string;
#[path = "suite/exponentiation.rs"]
mod exponentiation;
#[path = "suite/forwarding.rs"]
mod forwarding;
#[path = "suite/freeze_wrapper_integration.rs"]
mod freeze_wrapper_integration;
#[path = "suite/function_instanceof.rs"]
mod function_instanceof;
#[path = "suite/function_length.rs"]
mod function_length;
#[path = "suite/function_prototype_descriptor.rs"]
mod function_prototype_descriptor;
#[path = "suite/function_prototypes.rs"]
mod function_prototypes;
#[path = "suite/function_tables.rs"]
mod function_tables;
#[path = "suite/function_tdz.rs"]
mod function_tdz;
#[path = "suite/gc_growth.rs"]
mod gc_growth;
#[path = "suite/generator_function_prototype.rs"]
mod generator_function_prototype;
#[path = "suite/generator_invocation_this.rs"]
mod generator_invocation_this;
#[path = "suite/generator_loop_local_initialization.rs"]
mod generator_loop_local_initialization;
#[path = "suite/generator_nested_try_throw.rs"]
mod generator_nested_try_throw;
#[path = "suite/generator_return_throw.rs"]
mod generator_return_throw;
#[path = "suite/generator_suspension.rs"]
mod generator_suspension;
#[path = "suite/generator_to_string_tag.rs"]
mod generator_to_string_tag;
#[path = "suite/generator_yield_star.rs"]
mod generator_yield_star;
#[path = "suite/global_tdz.rs"]
mod global_tdz;
#[path = "suite/instanceof.rs"]
mod instanceof;
#[path = "suite/int8array_foundation.rs"]
mod int8array_foundation;
#[path = "suite/iteration_lexical.rs"]
mod iteration_lexical;
#[path = "suite/iterator_close.rs"]
mod iterator_close;
#[path = "suite/iterator_done_truthiness.rs"]
mod iterator_done_truthiness;
#[path = "suite/iterator_every.rs"]
mod iterator_every;
#[path = "suite/iterator_from.rs"]
mod iterator_from;
#[path = "suite/iterator_map_filter.rs"]
mod iterator_map_filter;
#[path = "suite/iterator_next_cache.rs"]
mod iterator_next_cache;
#[path = "suite/iterator_take_drop.rs"]
mod iterator_take_drop;
#[path = "suite/javascript.rs"]
mod javascript;
#[path = "suite/labelled_control_flow.rs"]
mod labelled_control_flow;
#[path = "suite/lazy_properties.rs"]
mod lazy_properties;
#[path = "suite/logical_assignment_name_evaluation.rs"]
mod logical_assignment_name_evaluation;
#[path = "suite/lookups.rs"]
mod lookups;
#[path = "suite/loops.rs"]
mod loops;
#[path = "suite/map_group_by.rs"]
mod map_group_by;
#[path = "suite/mapped_arguments.rs"]
mod mapped_arguments;
#[path = "suite/math.rs"]
mod math;
#[path = "suite/math_abs_sign.rs"]
mod math_abs_sign;
#[path = "suite/math_atan2.rs"]
mod math_atan2;
#[path = "suite/math_cbrt.rs"]
mod math_cbrt;
#[path = "suite/math_ceil.rs"]
mod math_ceil;
#[path = "suite/math_constants.rs"]
mod math_constants;
#[path = "suite/math_exp.rs"]
mod math_exp;
#[path = "suite/math_extreme.rs"]
mod math_extreme;
#[path = "suite/math_f16round.rs"]
mod math_f16round;
#[path = "suite/math_fround.rs"]
mod math_fround;
#[path = "suite/math_host_metadata.rs"]
mod math_host_metadata;
#[path = "suite/math_hyperbolic.rs"]
mod math_hyperbolic;
#[path = "suite/math_hypot.rs"]
mod math_hypot;
#[path = "suite/math_int32.rs"]
mod math_int32;
#[path = "suite/math_log10.rs"]
mod math_log10;
#[path = "suite/math_log2.rs"]
mod math_log2;
#[path = "suite/math_rounding_metadata.rs"]
mod math_rounding_metadata;
#[path = "suite/math_sqrt.rs"]
mod math_sqrt;
#[path = "suite/math_sum_precise.rs"]
mod math_sum_precise;
#[path = "suite/math_trig.rs"]
mod math_trig;
#[path = "suite/method_constructibility.rs"]
mod method_constructibility;
#[path = "suite/module_reuse.rs"]
mod module_reuse;
#[path = "suite/named_property_read.rs"]
mod named_property_read;
#[path = "suite/native_syntax.rs"]
mod native_syntax;
#[path = "suite/nonlexical_loop_scope.rs"]
mod nonlexical_loop_scope;
#[path = "suite/null_property_assignment.rs"]
mod null_property_assignment;
#[path = "suite/number_boxing.rs"]
mod number_boxing;
#[path = "suite/number_radix_exact.rs"]
mod number_radix_exact;
#[path = "suite/number_to_precision.rs"]
mod number_to_precision;
#[path = "suite/number_tostring.rs"]
mod number_tostring;
#[path = "suite/numeric_locals.rs"]
mod numeric_locals;
#[path = "suite/object_assign.rs"]
mod object_assign;
#[path = "suite/object_extensibility.rs"]
mod object_extensibility;
#[path = "suite/object_freeze.rs"]
mod object_freeze;
#[path = "suite/object_from_entries.rs"]
mod object_from_entries;
#[path = "suite/object_get_own_property_descriptors.rs"]
mod object_get_own_property_descriptors;
#[path = "suite/object_get_own_property_names.rs"]
mod object_get_own_property_names;
#[path = "suite/object_get_own_property_symbols.rs"]
mod object_get_own_property_symbols;
#[path = "suite/object_groupby.rs"]
mod object_groupby;
#[path = "suite/object_has_own.rs"]
mod object_has_own;
#[path = "suite/object_is.rs"]
mod object_is;
#[path = "suite/object_is_frozen.rs"]
mod object_is_frozen;
#[path = "suite/object_is_prototype_of.rs"]
mod object_is_prototype_of;
#[path = "suite/object_legacy_accessors.rs"]
mod object_legacy_accessors;
#[path = "suite/object_metadata.rs"]
mod object_metadata;
#[path = "suite/object_pattern_defaults.rs"]
mod object_pattern_defaults;
#[path = "suite/object_pattern_rest.rs"]
mod object_pattern_rest;
#[path = "suite/object_pattern_source.rs"]
mod object_pattern_source;
#[path = "suite/object_seal.rs"]
mod object_seal;
#[path = "suite/object_spread.rs"]
mod object_spread;
#[path = "suite/object_spread_hoisting.rs"]
mod object_spread_hoisting;
#[path = "suite/object_to_locale_string.rs"]
mod object_to_locale_string;
#[path = "suite/object_to_string.rs"]
mod object_to_string;
#[path = "suite/object_values_entries.rs"]
mod object_values_entries;
#[path = "suite/optional_chaining.rs"]
mod optional_chaining;
#[path = "suite/parameter_name_evaluation.rs"]
mod parameter_name_evaluation;
#[path = "suite/promise_all_settled.rs"]
mod promise_all_settled;
#[path = "suite/promise_any.rs"]
mod promise_any;
#[path = "suite/promise_capabilities.rs"]
mod promise_capabilities;
#[path = "suite/promise_catch.rs"]
mod promise_catch;
#[path = "suite/promise_combinator_metadata.rs"]
mod promise_combinator_metadata;
#[path = "suite/promise_combinators.rs"]
mod promise_combinators;
#[path = "suite/promise_finally_species.rs"]
mod promise_finally_species;
#[path = "suite/promise_intrinsic_object_create.rs"]
mod promise_intrinsic_object_create;
#[path = "suite/promise_resolve_brand.rs"]
mod promise_resolve_brand;
#[path = "suite/promise_then_species.rs"]
mod promise_then_species;
#[path = "suite/promise_thenable_call.rs"]
mod promise_thenable_call;
#[path = "suite/promise_try.rs"]
mod promise_try;
#[path = "suite/proper_tail_calls.rs"]
mod proper_tail_calls;
#[path = "suite/property_churn.rs"]
mod property_churn;
#[path = "suite/property_descriptors.rs"]
mod property_descriptors;
#[path = "suite/property_walk.rs"]
mod property_walk;
#[path = "suite/prototype_mutation.rs"]
mod prototype_mutation;
#[path = "suite/proxy.rs"]
mod proxy;
#[path = "suite/proxy_descriptor_has.rs"]
mod proxy_descriptor_has;
#[path = "suite/quickjs.rs"]
mod quickjs;
#[path = "suite/receivers.rs"]
mod receivers;
#[path = "suite/records.rs"]
mod records;
#[path = "suite/reflect_apply.rs"]
mod reflect_apply;
#[path = "suite/reflect_define_property.rs"]
mod reflect_define_property;
#[path = "suite/reflect_delete_property.rs"]
mod reflect_delete_property;
#[path = "suite/reflect_get.rs"]
mod reflect_get;
#[path = "suite/reflect_get_own_property_descriptor.rs"]
mod reflect_get_own_property_descriptor;
#[path = "suite/reflect_get_prototype_of.rs"]
mod reflect_get_prototype_of;
#[path = "suite/reflect_has.rs"]
mod reflect_has;
#[path = "suite/reflect_own_keys.rs"]
mod reflect_own_keys;
#[path = "suite/reflect_set.rs"]
mod reflect_set;
#[path = "suite/regexp_protocol.rs"]
mod regexp_protocol;
#[path = "suite/repl.rs"]
mod repl;
#[path = "suite/rest_parameters.rs"]
mod rest_parameters;
#[path = "suite/retained.rs"]
mod retained;
#[path = "suite/runtime_fast_paths.rs"]
mod runtime_fast_paths;
#[path = "suite/scalar_string_to_number.rs"]
mod scalar_string_to_number;
#[path = "suite/script_semantics.rs"]
mod script_semantics;
#[path = "suite/script_units.rs"]
mod script_units;
#[path = "suite/set_difference.rs"]
mod set_difference;
#[path = "suite/set_intersection.rs"]
mod set_intersection;
#[path = "suite/set_is_disjoint_from.rs"]
mod set_is_disjoint_from;
#[path = "suite/set_is_subset_of.rs"]
mod set_is_subset_of;
#[path = "suite/set_is_superset_of.rs"]
mod set_is_superset_of;
#[path = "suite/set_symmetric_difference.rs"]
mod set_symmetric_difference;
#[path = "suite/set_union.rs"]
mod set_union;
#[path = "suite/shared_builtins.rs"]
mod shared_builtins;
#[path = "suite/sloppy_this_coercion.rs"]
mod sloppy_this_coercion;
#[path = "suite/spread_expressions.rs"]
mod spread_expressions;
#[path = "suite/standard_library.rs"]
mod standard_library;
#[path = "suite/static_data_offsets.rs"]
mod static_data_offsets;
#[path = "suite/strict_arrow_delete.rs"]
mod strict_arrow_delete;
#[path = "suite/string_concat.rs"]
mod string_concat;
#[path = "suite/string_from_char_code.rs"]
mod string_from_char_code;
#[path = "suite/string_from_code_point.rs"]
mod string_from_code_point;
#[path = "suite/string_html_methods.rs"]
mod string_html_methods;
#[path = "suite/string_index_of.rs"]
mod string_index_of;
#[path = "suite/string_indexed.rs"]
mod string_indexed;
#[path = "suite/string_iterator.rs"]
mod string_iterator;
#[path = "suite/string_last_index_of.rs"]
mod string_last_index_of;
#[path = "suite/string_padding.rs"]
mod string_padding;
#[path = "suite/string_raw.rs"]
mod string_raw;
#[path = "suite/string_replace.rs"]
mod string_replace;
#[path = "suite/string_replace_all.rs"]
mod string_replace_all;
#[path = "suite/string_search_predicates.rs"]
mod string_search_predicates;
#[path = "suite/string_slice_chars.rs"]
mod string_slice_chars;
#[path = "suite/string_split.rs"]
mod string_split;
#[path = "suite/string_substr.rs"]
mod string_substr;
#[path = "suite/string_symbol_coercion.rs"]
mod string_symbol_coercion;
#[path = "suite/string_to_lower_case.rs"]
mod string_to_lower_case;
#[path = "suite/string_to_upper_case.rs"]
mod string_to_upper_case;
#[path = "suite/string_trim.rs"]
mod string_trim;
#[path = "suite/string_well_formed.rs"]
mod string_well_formed;
#[path = "suite/string_wrapper_methods.rs"]
mod string_wrapper_methods;
#[path = "suite/strings.rs"]
mod strings;
#[path = "suite/super_computed_assignment.rs"]
mod super_computed_assignment;
#[path = "suite/suppressed_error.rs"]
mod suppressed_error;
#[path = "suite/switch_semantics.rs"]
mod switch_semantics;
#[path = "suite/symbol_boxing.rs"]
mod symbol_boxing;
#[path = "suite/symbol_registry.rs"]
mod symbol_registry;
#[path = "suite/tagged_template.rs"]
mod tagged_template;
#[path = "suite/typedarray_16bit.rs"]
mod typedarray_16bit;
#[path = "suite/typedarray_32bit.rs"]
mod typedarray_32bit;
#[path = "suite/typedarray_at.rs"]
mod typedarray_at;
#[path = "suite/typedarray_bigint.rs"]
mod typedarray_bigint;
#[path = "suite/typedarray_copy_within.rs"]
mod typedarray_copy_within;
#[path = "suite/typedarray_every_some.rs"]
mod typedarray_every_some;
#[path = "suite/typedarray_fill.rs"]
mod typedarray_fill;
#[path = "suite/typedarray_float.rs"]
mod typedarray_float;
#[path = "suite/typedarray_reduce.rs"]
mod typedarray_reduce;
#[path = "suite/typedarray_reverse.rs"]
mod typedarray_reverse;
#[path = "suite/typedarray_search.rs"]
mod typedarray_search;
#[path = "suite/typedarray_set.rs"]
mod typedarray_set;
#[path = "suite/typedarray_slice.rs"]
mod typedarray_slice;
#[path = "suite/typedarray_subarray.rs"]
mod typedarray_subarray;
#[path = "suite/typedarray_to_locale_string.rs"]
mod typedarray_to_locale_string;
#[path = "suite/typedarray_to_reversed.rs"]
mod typedarray_to_reversed;
#[path = "suite/typedarray_with.rs"]
mod typedarray_with;
#[path = "suite/uint8array_base64.rs"]
mod uint8array_base64;
#[path = "suite/uint8array_base64_methods.rs"]
mod uint8array_base64_methods;
#[path = "suite/uint8array_foundation.rs"]
mod uint8array_foundation;
#[path = "suite/uint8array_hex.rs"]
mod uint8array_hex;
#[path = "suite/uint8array_iteration.rs"]
mod uint8array_iteration;
#[path = "suite/uint8array_numeric_keys.rs"]
mod uint8array_numeric_keys;
#[path = "suite/uint8clampedarray_foundation.rs"]
mod uint8clampedarray_foundation;
#[path = "suite/updates.rs"]
mod updates;
#[path = "suite/uri_builtins.rs"]
mod uri_builtins;
#[path = "suite/using_runtime.rs"]
mod using_runtime;
#[path = "suite/void_initializer_hoisting.rs"]
mod void_initializer_hoisting;
#[path = "suite/zoo.rs"]
mod zoo;
