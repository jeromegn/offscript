use tarnik::wasm;
use tarnik_ast::WatModule;

pub fn generate_module() -> WatModule {
    wasm! {
        // Not sure where to put this info, but here is the mapping of WASM values
        // to JS values:
        //
        // null - undefined
        // 0i31 - false
        // 1i31 - true
        // 2i31 - null
        // 3i31 - empty array element
        #[import("wasi_snapshot_preview1", "fd_write")]
        fn write(fd: i32, iov_start: i32, iov_len: i32, nwritten: i32) -> i32;

        #[import("wasi_snapshot_preview1", "proc_exit")]
        fn proc_exit(result: i32);

        #[import("wasi:io/poll@0.2.1", "poll")]
        fn poll_many(a1: i32, a2: i32, a3: i32);

        #[import("wasi:clocks/monotonic-clock@0.2.1", "subscribe-duration")]
        fn subscribe_duration(a: i64) -> i32;

        #[export("memory")]
        memory!("memory", 1);

        type InternalExceptionType = fn(i32);
        type JSExceptionType = fn(anyref);
        type GeneratorReturnType = fn(anyref);
        type WriteType = fn(i32, i32, i32, i32) -> i32;

        tag!(InternalException, InternalExceptionType);
        tag!(JSException, JSExceptionType);
        tag!(GeneratorReturn, GeneratorReturnType);

        static SAFE_INTEGER: f64 = 0x1FFFFFFFFFFFFF as f64;

        static TO_PRIMITIVE_NUMBER: i32 = 1;
        static TO_PRIMITIVE_STRING: i32 = 2;

        static PROPERTY_WRITABLE: i32     = 0b00000001;
        static PROPERTY_ENUMERABLE: i32   = 0b00000010;
        static PROPERTY_CONFIGURABLE: i32 = 0b00000100;
        static PROPERTY_IS_GETTER: i32    = 0b00001000;
        static PROPERTY_IS_SETTER: i32    = 0b00010000;
        // Private properties are checked before runtime, so I'm not even sure if
        // this is needed in the long run, but I decided to declare and use it for now,
        // and see how it goes
        static PROPERTY_IS_PRIVATE: i32   = 0b00100000;
        static PROPERTY_ANY: i32   = 0b11111111;

        static mut global_strict_mode: i32 = 0;
        static mut current_home_object: anyref = null;


        type I32Array = [mut i32];
        type I64Array = [mut i64];
        struct String {
            data: mut I32Array,
            length: mut i32
        }
        type StringArray = [mut Nullable<String>];
        struct ForInSeen {
            keys: mut StringArray,
            size: mut i32,
        }

        struct StaticString {
            offset: i32,
            length: i32
        }

        struct StringIteratorRecord {
            target: mut anyref,
            next_index: mut i32
        }

        // DisposableStack owns a linked LIFO chain. Each registration costs
        // one resource node; popping releases that node immediately, and move
        // transfers the head without copying the registered resources.
        struct DisposableStackRecord {
            disposed: mut i32,
            resources: mut anyref,
        }
        struct AsyncDisposableStackRecord {
            disposed: mut i32,
            resources: mut anyref,
            // Keep this branded record layout distinct from DisposableStackRecord:
            // Wasm GC canonicalizes structurally identical structs. Bit 0 also
            // records the stack-wide deferred Await required by nullish use().
            flags: mut i32,
        }
        struct DisposableResource {
            method: anyref,
            value: anyref,
            kind: i32,
            next: anyref,
        }
        struct AsyncDisposableResource {
            method: mut anyref,
            value: mut anyref,
            kind: mut i32,
            next: mut anyref,
        }

        struct InternedString {
            value: String,
            offset: i32,
        }
        type InternedStringArray = [mut Nullable<InternedString>];

        struct Symbol {
            identity: mut i32,
            description: Nullable<String>
        }

        type SymbolsMapEntries = [mut Nullable<Symbol>];
        struct SymbolsMap {
            entries: mut SymbolsMapEntries,
            length: mut i32
        }

        struct Property {
            value: mut anyref,
            flags: mut i32,
            // Zero until inserted into a string-keyed map. Once assigned, the
            // key is never changed: another map may use a different interner.
            key: mut i32
        }
        // Compact staged result of ToPropertyDescriptor. Presence and boolean
        // attributes share one i32; the three reference fields retain identity.
        struct FSSavedDescriptor {
            flags: i32,
            value: anyref,
            getter: anyref,
            setter: anyref,
        }
        type PropertiesArray = [Nullable<Property>];

        struct SymPropertyMapEntry {
            key: mut Symbol,
            value: mut Property
        }
        type PropertyEntriesArray = [mut Nullable<Property>];
        type SymPropertyEntriesArray = [mut Nullable<SymPropertyMapEntry>];
        type PropertyValuesArray = [mut anyref];
        rec! {
            struct PrivateElementDescriptor {
                kind: i32,
                storage_slot: i32,
                method: mut anyref,
                getter: mut anyref,
                setter: mut anyref,
            }
        }
        type PrivateElementDescriptors = [mut Nullable<PrivateElementDescriptor>];
        rec! {
            struct PrivateEnvironment {
                parent: Nullable<PrivateEnvironment>,
                descriptor_count: i32,
                instance_slot_count: i32,
                static_slot_count: i32,
                descriptors: PrivateElementDescriptors,
            }
        }
        type PrivateValues = [mut anyref];
        rec! {
            struct PrivateBrandRecord {
                environment: PrivateEnvironment,
                is_static: i32,
                values: PrivateValues,
                states: I32Array,
            }
        }
        type PrivateBrandArray = [mut Nullable<PrivateBrandRecord>];
        // Cold map state: ordinary known-name objects need neither a local
        // string interner nor symbol storage. Keep their typed lookup fields
        // in PropertyMap and allocate this state only on the first cold write.
        struct Interner {
            entries: mut InternedStringArray,
            length: mut i32,
            current_offset: mut i32,
            sym_entries: mut SymPropertyEntriesArray,
            sym_size: mut i32,
            // Kept separate from ordinary property/name/symbol entries. This
            // cold auxiliary record is created only when a map needs uncommon
            // string storage or a private field.
            private_brands: mut PrivateBrandArray,
        }
        rec! {
            struct PropertyShape {
                parent: Nullable<PropertyShape>,
                key: i32,
                keys: I32Array,
                id: i32,
            }
        }
        type PropertyShapes = [mut Nullable<PropertyShape>];
        struct PropertyMap {
            // Leading i64 avoids alignment padding between the i32/ref fields.
            key_filter: mut i64,
            entries: mut PropertyEntriesArray,
            size: mut i32,
            interner: mut Nullable<Interner>,
            identity: mut i32,
            shape: mut Nullable<PropertyShape>,
            values: mut PropertyValuesArray,
        }

        static VARIABLE_CONST: i32     = 0b00000001;
        static VARIABLE_LET: i32       = 0b00000010;
        static VARIABLE_VAR: i32       = 0b00000100;
        static VARIABLE_PARAM: i32     = 0b00001000;
        static VARIABLE_FUNC: i32      = 0b00010000;
        // Bindings backed by the global object's environment record.
        static VARIABLE_GLOBAL_OBJECT: i32 = 0b00100000;
        // Unlike intrinsic properties, declared global vars prevent later
        // global lexical declarations with the same name.
        static VARIABLE_GLOBAL_DECLARED: i32 = 0b01000000;
        // Compiler source identifiers use positive module-data offsets. This
        // negative key is an internal Scope entry and is never read through
        // JavaScript binding or reflection operations.
        static fs_private_environment_binding: i32 = (-2147483647 - 1);
        static FS_PRIVATE_INSTANCE_FIELD: i32 = 1;
        static FS_PRIVATE_STATIC_FIELD: i32 = 2;
        static FS_PRIVATE_INSTANCE_METHOD: i32 = 3;
        static FS_PRIVATE_STATIC_METHOD: i32 = 4;
        static FS_PRIVATE_INSTANCE_ACCESSOR: i32 = 5;
        static FS_PRIVATE_STATIC_ACCESSOR: i32 = 6;

        // Common binding metadata is an immediate (26-bit key, 5-bit flags).
        // Large/negative keys or unusual flags retain a lossless GC fallback.
        struct BindingMetadata {
            flags: i32,
            key: i32,
        }
        // Pairs of immutable metadata and mutable value. Captures refer to the
        // owning Scope + slot, so growth preserves shared binding identity.
        type EntriesArray = [mut anyref];

        // The scope owns its dense binding array directly. size counts pairs.
        struct Scope {
            parent: mut Nullable<Scope>,
            entries: mut EntriesArray,
            size: mut i32,
        }

        struct FunctionMetadata {
            new_target: anyref,
            current_constructor: mut anyref,
        }

        // Function types
        type JSArgs = [mut anyref];
        // TODO: I would prefer meta to be of type Nullable<FunctionMetadata>, but passing null
        // of a certain type is not well supported in tarnik yet, so for now I'm going with anyref
        type JSFunc = fn(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref;

        struct Function {
            scope: mut Scope,
            func: mut JSFunc,
            this: mut anyref,
            home_object: mut anyref,
            // null, a PropertyMap, or a lazy function-name string. The
            // existing slot carries names until property reflection/mutation
            // needs a full map.
            properties: mut anyref,
            own_prototype: mut anyref,
            builtin: mut i32,
            strict: mut i32,
        }

        // Materialized only by Function.prototype.bind; ordinary functions do
        // not pay for a bound target, argument list, or receiver field.
        struct BoundFunctionRecord {
            target: Function,
            bound_this: anyref,
            bound_arguments: JSArgs,
            bound_function: mut Nullable<Function>,
        }

        // Private three-argument callback forwarding used by array methods.
        // The target and receiver are captured once; invocation reuses the
        // caller's JSArgs frame instead of allocating/copying another list.
        struct Call3Record {
            target: Function,
            this_argument: anyref,
        }

        // struct Class {
        //     constructor: Nullable<JSFunc>,
        //
        // }

        struct AccessorMethod {
            get: mut Nullable<Function>,
            set: mut Nullable<Function>,
        }

        // Object types
        struct Object {
            properties: mut PropertyMap,
            own_prototype: mut anyref,
            value: mut anyref,
        }

        // ArrayBuffer's backing bytes are packed Wasm GC storage, shared by
        // its DataView objects and retained only while either remains live.
        type ArrayBufferBytes = [mut i8];
        struct ArrayBufferRecord {
            bytes: mut ArrayBufferBytes,
            max_byte_length: i32,
            resizable: i32,
            detached: mut i32,
        }
        // Wasm GC canonicalizes structurally identical types. Bit 3 of the
        // shared flags field distinguishes DataView from byte-array records
        // without increasing either view's allocation size.
        struct DataViewRecord {
            buffer: Object,
            byte_offset: i32,
            byte_length: i32,
            length_tracking: i32,
        }
        // Integer typed-array views share one packed backing record. Bit 0
        // tracks length; bit 1 selects signed interpretation; bit 2 selects
        // clamped writes; bits 4 and 5 select two- and four-byte elements.
        // Bit 3 remains the DataView record discriminator. Reusing the flags
        // avoids growing every view's GC object.
        struct Uint8ArrayRecord {
            buffer: Object,
            byte_offset: i32,
            byte_length: i32,
            length_tracking: i32,
        }
        struct Uint8ArrayIteratorRecord {
            // Exhaustion releases the view and its backing buffer.
            target: mut Nullable<Object>,
            next_index: mut i32,
            kind: i32,
        }
        // A bounded decode result. `bytes` is sized to min(target capacity,
        // floor(3 * input code units / 4)), computed without overflow, so
        // malformed input retains only its decoded prefix in byte storage.
        struct Base64DecodeResult {
            read: mut i32,
            written: mut i32,
            bytes: ArrayBufferBytes,
            error: mut i32,
        }
        struct ArrayIteratorRecord {
            target: mut anyref,
            next_index: mut f64,
            kind: i32,
        }

        // Arguments keep a private snapshot of the call buffer until an
        // operation needs ordinary descriptors. The wrapper remains the same
        // JS object before and after materialization, including in getters.
        struct ArgumentsObject {
            values: mut Nullable<JSArgs>,
            properties: mut Nullable<PropertyMap>,
            own_prototype: mut anyref,
            callee: anyref,
            unmapped: i32,
        }

        struct GlobalThis {
            properties: mut PropertyMap,
            own_prototype: mut anyref,
        }

        struct Number {
            // Primitive boxes may be shared; updates always produce a value.
            value: f64
        }

        struct BigInt {
            negative: i32,
            digits: I32Array,
        }

        type AnyrefArray = [mut anyref];

        struct Array {
            array: mut AnyrefArray,
            length: mut i32,
            // Bit 0: length is writable. Bit 1: populated dense elements
            // are nonwritable/nonconfigurable after Object.freeze. Bit 2: populated
            // dense elements are nonconfigurable (but writable) after Object.seal.
            length_writable: mut i32,
            properties: mut Nullable<PropertyMap>,
            own_prototype: mut anyref,
        }

        type PollableFunction = fn(scope: Scope, this: anyref) -> anyref;
        struct Pollable {
            id: i32,
            func: anyref
        }
        type PollablesArray = [mut Nullable<Pollable>];
        type FunctionArray = [mut Nullable<Function>];

        rec! {
            type PromisesArray = [mut Nullable<Promise>];
            struct Promise {
                properties: mut Nullable<PropertyMap>,
                success_result: mut anyref,
                error_result: mut anyref,
                then_callback: mut Nullable<Function>,
                catch_callback: mut Nullable<Function>,
                finally_callback: mut Nullable<Function>,
                resolved: mut i32,
                errored: mut i32,
                chained_promises: mut PromisesArray,
                own_prototype: mut anyref,
            }
        }

        struct AsyncGenerator {
            properties: mut PropertyMap,
            own_prototype: mut anyref,
            // TODO: not sure if this has to be a Function, maybe just a reference would be enough?
            next_callback: mut Function,
        }

        struct Generator {
            properties: mut PropertyMap,
            own_prototype: mut anyref,
            // TODO: not sure if this has to be a Function, maybe just a reference would be enough?
            next_callback: mut Function,
            executing: mut i32,
            started: mut i32,
            completed: mut i32,
        }

        struct GeneratorResume {
            kind: i32,
            value: anyref,
        }

        struct GeneratorResult {
            next_callback: Function,
            result: anyref,
            done: i32,
        }

        // Types for saving primitives on the stack
        type StackArray = [mut anyref];
        struct StackI32 { value: i32 }
        struct StackI64 { value: i64 }
        struct StackF32 { value: f32 }
        struct StackF64 { value: f64 }

        struct Thenable {
            // the object with .then method itself
            thenable: anyref,
            // callback function
            callback: Function,
            // reference to the function that was paused when running thenable
            // TODO: I don't think we need it with callbacks version, it was useful only for
            // asyncify version
            // caller: JSFunc,
            // TODO: again, I think it's not really needed here
            // result: anyref,
        }

        type Thenables = [mut Nullable<Thenable>];

        // TODO; allow to insert valus from outside the macro, for now it's fine to just use
        // something big enough to allow small scripts to run
        static mut free_memory_offset: i32 = 30000;
        static mut data_offsets_offset: i32 = 0;
        // Ferroscript replaces these constants when lookup acceleration is on.
        // Slot caches contain indices only: every hit rechecks the live entry.
        // Once an indexed property appears on an intrinsic array prototype,
        // holes take the general prototype-aware path for the instance lifetime.
        static mut fs_array_indexed_prototype_clean: i32 = 1;
        static fs_lookup_cache_enabled: i32 = 0;
        static fs_string_index_offset: i32 = 0;
        static fs_string_index_mask: i32 = 0;
        static fs_small_index_offset: i32 = 0;
        static fs_string_concat_enabled: i32 = 0;
        static fs_property_slots_offset: i32 = 0;
        static fs_variable_slots_offset: i32 = 0;
        // Zero-length storage cannot be mutated. Each map allocates its own
        // symbol entries on the first insertion.
        static fs_empty_symbol_entries: SymPropertyEntriesArray = [];
        static fs_empty_interned_strings: InternedStringArray = [];
        static fs_empty_property_entries: PropertyEntriesArray = [];
        static fs_empty_string_array: StringArray = [];
        static fs_empty_scope_entries: EntriesArray = [];
        static fs_empty_property_values: PropertyValuesArray = [];
        static fs_empty_private_brands: PrivateBrandArray = [];
        // Promise resolving callbacks often remain lazy; share the immutable
        // empty function name for the rare already-materialized case.
        static mut fs_empty_function_name: Nullable<StaticString> = null;
        // JS Array wrappers remain distinct; fixed-length empty storage has no
        // writable cells and can be shared until the first insertion.
        static fs_empty_array_elements: AnyrefArray = [];
        static fs_empty_i32_array: I32Array = [];
        static fs_empty_binary_bytes: ArrayBufferBytes = [];
        // BigInt primitives are immutable and zero has no writable digits.
        static fs_zero_bigint: BigInt = BigInt { negative: 0, digits: [] };
        static fs_one_bigint: BigInt = BigInt { negative: 0, digits: [1] };
        static fs_negative_one_bigint: BigInt = BigInt { negative: 1, digits: [1] };
        static fs_empty_property_shape: PropertyShape = PropertyShape {
            parent: null, key: 0, keys: [], id: 0
        };
        // A fixed, non-evicting transition cache. Unknown shapes fall back when
        // full; ancestors cannot accumulate outside this bounded table.
        static mut fs_property_shapes: PropertyShapes = [];
        static mut fs_property_shape_hints: PropertyShapes = [];
        static mut fs_property_shape_count: i32 = 0;
        static fs_compact_properties_enabled: i32 = 0;
        static mut global_scope: Nullable<Scope> = null;
        static mut promise_prototype: Nullable<Object> = null;
        // The guest Promise shim registers once during runtime installation.
        // Keep its identity in the runtime, rather than looking up a mutable
        // global binding during Reflect.construct.
        static mut fs_promise_shim_constructor: Nullable<Function> = null;
        static mut generator_prototype: Nullable<Object> = null;
        static mut generator_function_prototype: Nullable<Object> = null;
        static mut async_function_prototype: Nullable<Object> = null;
        static mut global_async_function_constructor: Nullable<Function> = null;
        static mut async_generator_prototype: Nullable<Object> = null;
        static mut global_generator_constructor: Nullable<Function> = null;
        static mut current_generator_function: Nullable<Function> = null;
        // The active callable is invocation state, restored on normal and
        // exceptional exits. Arguments objects retain the actual function.
        static mut current_function: Nullable<Function> = null;
        static mut fs_throw_type_error_function: Nullable<Function> = null;
        static mut fs_throw_type_error_accessor: Nullable<AccessorMethod> = null;
        static mut global_async_generator_constructor: Nullable<Function> = null;
        static mut global_object_prototype: Nullable<Object> = null;
        static mut global_array_prototype: Nullable<Object> = null;
        static mut global_function_prototype: Nullable<Function> = null;
        static mut fs_function_has_instance: Nullable<Function> = null;
        static mut fs_object_constructor: Nullable<Function> = null;
        static mut fs_function_constructor: Nullable<Function> = null;
        static mut fs_array_constructor: Nullable<Function> = null;
        static mut fs_number_constructor: Nullable<Function> = null;
        static mut fs_boolean_constructor: Nullable<Function> = null;
        static mut fs_string_constructor: Nullable<Function> = null;
        static mut fs_promise_constructor: Nullable<Function> = null;
        static mut fs_arraybuffer_constructor: Nullable<Function> = null;
        static mut fs_dataview_constructor: Nullable<Function> = null;
        static mut fs_typedarray_constructor: Nullable<Function> = null;
        static mut fs_uint8array_constructor: Nullable<Function> = null;
        static mut fs_int8array_constructor: Nullable<Function> = null;
        static mut fs_int16array_constructor: Nullable<Function> = null;
        static mut fs_uint16array_constructor: Nullable<Function> = null;
        static mut fs_int32array_constructor: Nullable<Function> = null;
        static mut fs_uint32array_constructor: Nullable<Function> = null;
        static mut fs_float32array_constructor: Nullable<Function> = null;
        static mut fs_float64array_constructor: Nullable<Function> = null;
        static mut fs_bigint64array_constructor: Nullable<Function> = null;
        static mut fs_biguint64array_constructor: Nullable<Function> = null;
        static mut fs_uint8clampedarray_constructor: Nullable<Function> = null;
        static mut fs_builtin_apply: Nullable<Function> = null;
        static mut global_number_prototype: Nullable<Object> = null;
        static mut global_boolean_prototype: Nullable<Object> = null;
        static mut global_string_prototype: Nullable<Object> = null;
        static mut global_bigint_prototype: Nullable<Object> = null;
        static mut global_typedarray_prototype: Nullable<Object> = null;
        static mut global_uint8array_prototype: Nullable<Object> = null;
        static mut global_int8array_prototype: Nullable<Object> = null;
        static mut global_int16array_prototype: Nullable<Object> = null;
        static mut global_uint16array_prototype: Nullable<Object> = null;
        static mut global_int32array_prototype: Nullable<Object> = null;
        static mut global_uint32array_prototype: Nullable<Object> = null;
        static mut global_float32array_prototype: Nullable<Object> = null;
        static mut global_float64array_prototype: Nullable<Object> = null;
        static mut global_bigint64array_prototype: Nullable<Object> = null;
        static mut global_biguint64array_prototype: Nullable<Object> = null;
        static mut global_uint8clampedarray_prototype: Nullable<Object> = null;
        static mut global_array_iterator_prototype: Nullable<Object> = null;
        static mut global_array_values: Nullable<Function> = null;
        static mut global_array_iterator_next: Nullable<Function> = null;
        static mut global_iterator_prototype: Nullable<Object> = null;
        static mut global_string_iterator_prototype: Nullable<Object> = null;
        static mut global_disposable_stack_prototype: Nullable<Object> = null;
        static mut fs_disposable_stack_constructor: Nullable<Function> = null;
        static mut global_async_disposable_stack_prototype: Nullable<Object> = null;
        static mut fs_async_disposable_stack_constructor: Nullable<Function> = null;
        static mut global_symbol_prototype: Nullable<Object> = null;
        static mut global_arraybuffer_prototype: Nullable<Object> = null;
        static mut global_dataview_prototype: Nullable<Object> = null;
        static mut fs_reference_error_constructor: Nullable<Function> = null;
        static mut fs_type_error_constructor: Nullable<Function> = null;
        static mut fs_range_error_constructor: Nullable<Function> = null;
        static mut fs_syntax_error_constructor: Nullable<Function> = null;
        static mut fs_eval_error_constructor: Nullable<Function> = null;
        static mut fs_uri_error_constructor: Nullable<Function> = null;
        static mut fs_error_constructor: Nullable<Function> = null;
        static mut fs_aggregate_error_constructor: Nullable<Function> = null;
        static mut fs_suppressed_error_constructor: Nullable<Function> = null;
        static mut fs_error_prototype: Nullable<Object> = null;
        static mut fs_error_data_marker: Nullable<Object> = null;
        static mut fs_reference_error_prototype: Nullable<Object> = null;
        static mut fs_type_error_prototype: Nullable<Object> = null;
        static mut fs_range_error_prototype: Nullable<Object> = null;
        static mut fs_syntax_error_prototype: Nullable<Object> = null;
        static mut fs_eval_error_prototype: Nullable<Object> = null;
        static mut fs_uri_error_prototype: Nullable<Object> = null;
        static mut fs_aggregate_error_prototype: Nullable<Object> = null;
        static mut fs_suppressed_error_prototype: Nullable<Object> = null;
        // Reused by AggregateError's per-instance InstallErrorCause check.
        static mut fs_error_cause_key: Nullable<String> = null;
        static mut pollables: PollablesArray = [null; 2];
        static mut current_string_lookup: Nullable<String> = null;
        static mut global_this: Nullable<GlobalThis>  = null;
        // A false-positive-only filter lets cached object bindings avoid a
        // reverse scan when no global lexical binding can share their name.
        static mut fs_global_lexical_filter: i64 = 0;
        static mut symbols: SymbolsMap = SymbolsMap {
            entries: [],
            length: 0
        };
        static mut symbol_iterator: Nullable<Symbol> = null;
        static mut symbol_async_iterator: Nullable<Symbol> = null;
        static mut symbol_dispose: Nullable<Symbol> = null;
        static mut symbol_to_primitive: Nullable<Symbol> = null;
        static mut symbol_has_instance: Nullable<Symbol> = null;
        static mut symbol_is_concat_spreadable: Nullable<Symbol> = null;
        static mut symbol_match: Nullable<Symbol> = null;
        static mut symbol_match_all: Nullable<Symbol> = null;
        static mut symbol_replace: Nullable<Symbol> = null;
        static mut symbol_search: Nullable<Symbol> = null;
        static mut symbol_species: Nullable<Symbol> = null;
        static mut symbol_split: Nullable<Symbol> = null;
        static mut symbol_to_string_tag: Nullable<Symbol> = null;
        static mut symbol_unscopables: Nullable<Symbol> = null;
        static mut symbol_async_dispose: Nullable<Symbol> = null;
        static mut thenables: Thenables = [null; 5];

        // Memory management functions required by the Component Model
        #[export("cabi_realloc")]
        fn cabi_realloc(old_ptr: i32, old_size: i32, align: i32, new_size: i32) -> i32 {
            // Simple bump allocator for this example
            let ptr: i32 = 1024;
            return ptr;
        }

        #[export("canonical_abi_free")]
        fn canonical_abi_free(ptr: i32, size: i32) {
            // TODO: implement something sensible here or find examples on how
            // it's usually done
        }

        fn create_function_metadata(new_target: anyref) -> FunctionMetadata {
            return FunctionMetadata {
                new_target: new_target,
                current_constructor: new_target,
            };
        }

        fn fs_create_function_metadata(new_target: anyref, current_constructor: anyref) -> FunctionMetadata {
            return FunctionMetadata {
                new_target: new_target,
                current_constructor: current_constructor,
            };
        }

        fn fs_current_constructor(meta: anyref) -> anyref {
            if ref_test!(meta, null) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Class constructor cannot be invoked without 'new'")));
            }
            return (meta as FunctionMetadata).current_constructor;
        }

        fn fs_class_constructor_call_error() {
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Class constructor cannot be invoked without 'new'")));
        }

        fn fs_call_super(meta: anyref, constructor: Function, this: anyref, arguments: JSArgs) -> anyref {
            let metadata: FunctionMetadata = meta as FunctionMetadata;
            let previous_constructor: anyref = metadata.current_constructor;
            let result: anyref;
            metadata.current_constructor = constructor;
            try {
                result = call_function(constructor, this, arguments, meta);
            } catch(JSException, exception: anyref) {
                metadata.current_constructor = previous_constructor;
                throw!(JSException, exception);
            }
            metadata.current_constructor = previous_constructor;
            return result;
        }

        fn enable_global_strict_mode() {
            global_strict_mode = 1;
        }

        fn push_thenable(callback: Function, thenable_obj: anyref) -> anyref {
            let len: i32 = len!(thenables);
            let mut i: i32 = 0;

            while i < len {
                if ref_test!(thenables[i], null) {
                    thenables[i] = Thenable {
                        thenable: thenable_obj,
                        callback: callback
                    };

                    return null;
                }
                i += 1;
            }

            // TODO: at the moment we don't extend the array if it's full. for now it's fine as
            // I'm creating the array with 100 elements, but eventually the initial array could be
            // smaller and then we extend it as needed
            return null;
        }

        fn process_thenables() {
            // log(create_arguments_1(create_string_from_array("process thenables")));
            let len: i32 = len!(thenables);
            let mut i: i32 = 0;

            while i < len {
                if !ref_test!(thenables[i], null) {
                    // log(create_arguments_1(create_string_from_array("found thenable")));
                    let thenable: Thenable = thenables[i] as Thenable;
                    thenables[i] = null;

                    set_then_callback(thenable.thenable, thenable.callback);
                    // the processed thenable could add more, so let's restart
                    // TODO: return_call should be used here, so we don't crash the stack
                    process_thenables();
                    return;
                }
                i += 1;
            }
        }

        fn new_pollable(id: i32, func: anyref) -> Pollable {
            return Pollable { id: id, func: func };
        }

        fn create_new_promise() -> Promise {
            return Promise {
                properties: null,
                success_result: null,
                error_result: null,
                then_callback: null,
                catch_callback: null,
                finally_callback: null,
                resolved: 0,
                errored: 0,
                chained_promises: [null; 1],
                own_prototype: null
            };
        }

        fn create_generator_prototype() -> Object {
            let object: Object = create_object();

            set_property_sym(object, symbol_to_string_tag as Symbol, Property {
                value: new_static_string(data!("Generator"), 9),
                flags: PROPERTY_CONFIGURABLE,
                key: 0,
            });

            set_property(object, data!("next"), Property {
                value: fs_named_builtin(
                    new_function(global_scope as Scope, Generator_next, null),
                    data!("next"),
                    1,
                ),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0,
            });
            set_property(object, data!("return"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Generator_return, null), data!("return"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0,
            });
            set_property(object, data!("throw"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Generator_throw, null), data!("throw"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0,
            });

            return object;
        }

        fn create_generator_function_prototype() -> Object {
            let object: Object = create_object();
            object.own_prototype = global_function_prototype;
            set_property(object, data!("constructor"), Property {
                value: global_generator_constructor as Function,
                flags: PROPERTY_CONFIGURABLE,
                key: 0,
            });
            set_property(object, data!("prototype"), Property {
                value: generator_prototype as Object,
                flags: PROPERTY_CONFIGURABLE,
                key: 0,
            });
            set_property_sym(object, symbol_to_string_tag as Symbol, Property {
                value: new_static_string(data!("GeneratorFunction"), 17),
                flags: PROPERTY_CONFIGURABLE,
                key: 0,
            });
            return object;
        }

        fn create_async_function_prototype() -> Object {
            let object: Object = create_object();
            object.own_prototype = global_function_prototype;
            set_property(object, data!("constructor"), Property {
                value: global_async_function_constructor as Function,
                flags: PROPERTY_CONFIGURABLE,
                key: 0
            });
            set_property_sym(object, symbol_to_string_tag as Symbol, Property {
                value: new_static_string(data!("AsyncFunction"), 13),
                flags: PROPERTY_CONFIGURABLE,
                key: 0
            });
            return object;
        }

        fn create_async_generator_prototype() -> Object {
            let object: Object = create_object();

            set_property(object, data!("next"),
                create_property_function(global_scope as Scope, AsyncGenerator_next, null));

            set_property(object, data!("constructor"),
                create_property_function(global_scope as Scope, AsyncGenerator_constructor, null));

            return object;
        }

        fn create_promise_prototype() -> Object {
            let object: Object = create_object();

            set_property(object, data!("then"),
                create_property_function(global_scope as Scope, Promise_then, null));

            set_property(object, data!("catch"),
                create_property_function(global_scope as Scope, Promise_catch, null));

            set_property(object, data!("finally"),
                create_property_function(global_scope as Scope, Promise_finally, null));

            set_property(object, data!("toString"),
                create_property_function(global_scope as Scope, Promise_toString, null));

            set_property(object, data!("constructor"),
                fs_constructible_property(create_property_function(global_scope as Scope, Promise_constructor, null)));

            return object;
        }

        fn Promise_toString(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return new_static_string(data!("[object Promise]"), 16);
        }

        fn Promise_catch(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let new_promise: Promise = create_new_promise();
            new_promise.own_prototype = promise_prototype;
            let promise: Promise = this as Promise;
            let catch_args: JSArgs;

            // If no arguments, return empty promise
            if len!(arguments) == 0 {
                return new_promise;
            }

            // If we have an argument, pass it as second argument to then()
            if len!(arguments) > 0 {
                catch_args = create_arguments_2(null, arguments[0]);
                Promise_then(scope, new_promise, catch_args, null);
            }

            return new_promise;
        }

        fn create_global_this() -> GlobalThis {
            return GlobalThis {
                properties: create_propertymap(),
                own_prototype: global_object_prototype as Object
            };
        }

        fn create_object_prototype() -> Object {
            let object: Object = global_object_prototype as Object;

            set_property(object, data!("toString"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_toString, null), data!("toString"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("toLocaleString"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_toLocaleString, null), data!("toLocaleString"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("hasOwnProperty"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_hasOwnProperty, null), data!("hasOwnProperty"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("isPrototypeOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_isPrototypeOf, null), data!("isPrototypeOf"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("propertyIsEnumerable"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_propertyIsEnumerable, null), data!("propertyIsEnumerable"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("valueOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_valueOf, null), data!("valueOf"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("__defineGetter__"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_defineGetter, null), data!("__defineGetter__"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("__defineSetter__"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_defineSetter, null), data!("__defineSetter__"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("__lookupGetter__"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_lookupGetter, null), data!("__lookupGetter__"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("__lookupSetter__"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_lookupSetter, null), data!("__lookupSetter__"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            object.own_prototype = null;
            return object;
        }

        fn create_array_prototype() -> Object {
            let object: Object = create_object();

            set_property(object, data!("indexOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Array_indexOf, null), data!("indexOf"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("lastIndexOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Array_lastIndexOf, null), data!("lastIndexOf"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("toString"),
                create_property_function(global_scope as Scope, Array_toString, null));

            set_property(object, data!("join"),
                create_property_function(global_scope as Scope, Array_join, null));

            set_property(object, data!("at"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Array_at, null), data!("at"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("toReversed"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Array_toReversed, null), data!("toReversed"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            let values: Function = fs_named_builtin(new_function(global_scope as Scope, Array_values, null), data!("values"), 0);
            global_array_values = values;
            set_property(object, data!("values"), Property {
                value: values, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("keys"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Array_keys, null), data!("keys"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("entries"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Array_entries, null), data!("entries"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property_sym(object, symbol_iterator as Symbol, Property {
                value: values, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            // let length_getter: Function = new_function(global_scope as Scope, Array_length, null);
            // let length_setter: Function = new_function(global_scope as Scope, Array_set_length, null);
            // set_property(object, data!("length"),
            //     Property {
            //         value: AccessorMethod { get: length_getter, set: length_setter },
            //         flags: PROPERTY_IS_GETTER | PROPERTY_IS_SETTER | PROPERTY_WRITABLE
            //     });

            object.own_prototype = global_object_prototype as Object;
            return object;
        }

        fn create_known_symbols() {
            symbol_iterator = Symbol { identity: 0, description: create_string_from_array("Symbol.iterator") };
            symbol_async_iterator = Symbol { identity: 0, description: create_string_from_array("Symbol.asyncIterator") };
            symbol_dispose = Symbol { identity: 0, description: create_string_from_array("Symbol.dispose") };
            symbol_to_primitive = Symbol { identity: 0, description: create_string_from_array("Symbol.toPrimitive") };
            symbol_has_instance = Symbol { identity: 0, description: create_string_from_array("Symbol.hasInstance") };
            symbol_is_concat_spreadable = Symbol { identity: 0, description: create_string_from_array("Symbol.isConcatSpreadable") };
            symbol_match = Symbol { identity: 0, description: create_string_from_array("Symbol.match") };
            symbol_match_all = Symbol { identity: 0, description: create_string_from_array("Symbol.matchAll") };
            symbol_replace = Symbol { identity: 0, description: create_string_from_array("Symbol.replace") };
            symbol_search = Symbol { identity: 0, description: create_string_from_array("Symbol.search") };
            symbol_species = Symbol { identity: 0, description: create_string_from_array("Symbol.species") };
            symbol_split = Symbol { identity: 0, description: create_string_from_array("Symbol.split") };
            symbol_to_string_tag = Symbol { identity: 0, description: create_string_from_array("Symbol.toStringTag") };
            symbol_unscopables = Symbol { identity: 0, description: create_string_from_array("Symbol.unscopables") };
            symbol_async_dispose = Symbol { identity: 0, description: create_string_from_array("Symbol.asyncDispose") };
        }

        fn create_symbol_prototype(constructor: Function) -> Object {
            let object: Object = create_object();

            set_property(object, data!("constructor"), Property { value: constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });

            set_property(object, data!("toString"), Property { value: fs_named_builtin(new_function(global_scope as Scope, Symbol_toString, null), data!("toString"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });

            set_property(object, data!("valueOf"), Property { value: fs_named_builtin(new_function(global_scope as Scope, Symbol_valueOf, null), data!("valueOf"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            fs_binary_getter(object, data!("description"), fs_named_builtin(new_function(global_scope as Scope, Symbol_description, null), data!("get description"), 0));

            object.own_prototype = global_object_prototype as Object;
            return object;
        }

        fn setup_array_constructor(constructor: Function) {
            set_property(constructor, data!("prototype"), create_bare_property(global_array_prototype));
            // Arrays inherit their constructor from Array.prototype. Install
            // the actual global constructor so array literals, rest arrays,
            // and Array() results all expose the same function identity.
            set_property(global_array_prototype as Object, data!("constructor"), Property {
                value: constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(constructor, data!("from"),
                create_property_function(global_scope as Scope, Array_from, null));

            set_property(constructor, data!("of"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Array_of, null), data!("of"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(constructor, data!("isArray"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Array_isArray, null), data!("isArray"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
        }

        fn setup_symbol_constructor(symbol_constructor: Function) {
            create_known_symbols();
            set_property_sym(global_symbol_prototype as Object, symbol_to_primitive as Symbol, Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Symbol_toPrimitive, null), data!("[Symbol.toPrimitive]"), 1),
                flags: PROPERTY_CONFIGURABLE, key: 0
            });
            set_property_sym(global_symbol_prototype as Object, symbol_to_string_tag as Symbol, Property {
                value: new_static_string(data!("Symbol"), 6), flags: PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(symbol_constructor, data!("prototype"), create_bare_property(global_symbol_prototype));
            set_property(symbol_constructor, data!("for"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Symbol_for, null), data!("for"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(symbol_constructor, data!("keyFor"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Symbol_keyFor, null), data!("keyFor"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(symbol_constructor, data!("iterator"), create_bare_property(symbol_iterator));
            set_property(symbol_constructor, data!("asyncIterator"), create_bare_property(symbol_async_iterator));
            set_property(symbol_constructor, data!("dispose"), create_bare_property(symbol_dispose));
            set_property(symbol_constructor, data!("toPrimitive"), create_bare_property(symbol_to_primitive));
            set_property(symbol_constructor, data!("hasInstance"), create_bare_property(symbol_has_instance));
            set_property(symbol_constructor, data!("isConcatSpreadable"), create_bare_property(symbol_is_concat_spreadable));
            set_property(symbol_constructor, data!("match"), create_bare_property(symbol_match));
            set_property(symbol_constructor, data!("matchAll"), create_bare_property(symbol_match_all));
            set_property(symbol_constructor, data!("replace"), create_bare_property(symbol_replace));
            set_property(symbol_constructor, data!("search"), create_bare_property(symbol_search));
            set_property(symbol_constructor, data!("species"), create_bare_property(symbol_species));
            set_property(symbol_constructor, data!("split"), create_bare_property(symbol_split));
            set_property(symbol_constructor, data!("toStringTag"), create_bare_property(symbol_to_string_tag));
            set_property(symbol_constructor, data!("unscopables"), create_bare_property(symbol_unscopables));
            set_property(symbol_constructor, data!("asyncDispose"), create_bare_property(symbol_async_dispose));
        }

        fn setup_object_constructor(constructor: Function) {
            set_property(constructor, data!("assign"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_assign, null), data!("assign"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(constructor, data!("is"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_is, null), data!("is"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(constructor, data!("hasOwn"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_hasOwn, null), data!("hasOwn"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(constructor, data!("create"),
                create_property_function(global_scope as Scope, Object_create, null));

            set_property(constructor, data!("getPrototypeOf"),
                create_property_function(global_scope as Scope, Object_getPrototypeOf, null));
            set_property(constructor, data!("preventExtensions"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_preventExtensions, null), data!("preventExtensions"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(constructor, data!("isExtensible"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_isExtensible, null), data!("isExtensible"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(constructor, data!("isFrozen"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_isFrozen, null), data!("isFrozen"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(constructor, data!("isSealed"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_isSealed, null), data!("isSealed"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(constructor, data!("seal"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_seal, null), data!("seal"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(constructor, data!("freeze"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_freeze, null), data!("freeze"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(constructor, data!("setPrototypeOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_setPrototypeOf, null), data!("setPrototypeOf"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(constructor, data!("defineProperty"),
                create_property_function(global_scope as Scope, Object_defineProperty, null));

            set_property(constructor, data!("defineProperties"),
                create_property_function(global_scope as Scope, Object_defineProperties, null));

            set_property(constructor, data!("getOwnPropertyNames"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_getOwnPropertyNames, null), data!("getOwnPropertyNames"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });

            set_property(constructor, data!("getOwnPropertySymbols"),
                Property {
                    value: fs_named_builtin(new_function(global_scope as Scope, Object_getOwnPropertySymbols, null), data!("getOwnPropertySymbols"), 1),
                    flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                    key: 0
                });

            set_property(constructor, data!("keys"),
                create_property_function(global_scope as Scope, Object_keys, null));

            set_property(constructor, data!("values"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_values, null), data!("values"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            set_property(constructor, data!("entries"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_entries, null), data!("entries"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });

            set_property(constructor, data!("fromEntries"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_fromEntries, null), data!("fromEntries"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });

            set_property(constructor, data!("groupBy"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_groupBy, null), data!("groupBy"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });

            set_property(constructor, data!("getOwnPropertyDescriptor"),
                create_property_function(global_scope as Scope, Object_getOwnPropertyDescriptor, null));

            set_property(constructor, data!("getOwnPropertyDescriptors"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Object_getOwnPropertyDescriptors, null), data!("getOwnPropertyDescriptors"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
        }

        fn Object_assign(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = ToObject(first_argument_or_null(arguments));
            // Reuse one fixed argument vector for each [[Set]] operation; do
            // not allocate a JSArgs array per copied property.
            let set_arguments: JSArgs = [null; 3];
            set_arguments[0] = target;
            let source_index: i32 = 1;
            while source_index < len!(arguments) {
                let source_value: anyref = arguments[source_index];
                source_index += 1;
                // Keep the nullish skip as an explicit guard. Tarnik's
                // `continue` lowering here can escape the source loop's
                // intended control flow in nested generated code.
                if !is_null_or_undefined(source_value) {
                let source: anyref = ToObject(source_value);

                // OwnPropertyKeys is snapshotted before any source getter runs.
                // Keep symbol keys in a private Wasm array so mutations by
                // string-key getters cannot add, remove, or reorder the list.
                let string_keys: StringArray = get_own_property_names(source);
                let symbol_keys: AnyrefArray = fs_empty_array_elements;
                let symbol_count: i32 = 0;
                let maybe_properties: Nullable<PropertyMap> = fs_existing_propertymap(source);
                if !ref_test!(maybe_properties, null) {
                    let source_properties: PropertyMap = maybe_properties as PropertyMap;
                    if !ref_test!(source_properties.interner, null) {
                        let interner: Interner = source_properties.interner as Interner;
                        symbol_count = interner.sym_size;
                        if symbol_count > 0 {
                            symbol_keys = [null; symbol_count];
                            let entries: SymPropertyEntriesArray = interner.sym_entries;
                            let symbol_index: i32 = 0;
                            while symbol_index < symbol_count {
                                symbol_keys[symbol_index] = (entries[symbol_index] as SymPropertyMapEntry).key;
                                symbol_index += 1;
                            }
                        }
                    }
                }

                let key_index: i32 = 0;
                while key_index < len!(string_keys) {
                    let string_key: String = string_keys[key_index] as String;
                    if fs_is_own_enumerable_string(source, string_key) {
                        let value: anyref = get_property_or_array_value(source, string_key);
                        set_arguments[1] = string_key;
                        set_arguments[2] = value;
                        if !is_true(Reflect_set(scope, null, set_arguments, null)) {
                            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot assign to target property")));
                        }
                    }
                    key_index += 1;
                }

                let symbol_index: i32 = 0;
                while symbol_index < symbol_count {
                    let symbol_key: Symbol = symbol_keys[symbol_index] as Symbol;
                    let property: Nullable<Property> = get_own_property_sym(source, symbol_key);
                    // Tarnik's `&&` evaluates both operands, so keep the
                    // descriptor cast behind a real null guard. A preceding
                    // string getter may have deleted this snapshotted symbol.
                    if !ref_test!(property, null) {
                        if (property as Property).flags & PROPERTY_ENUMERABLE != 0 {
                            let value: anyref = get_property_value_sym(source, symbol_key);
                            set_arguments[1] = symbol_key;
                            set_arguments[2] = value;
                            if !is_true(Reflect_set(scope, null, set_arguments, null)) {
                                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot assign to target property")));
                            }
                        }
                    }
                    symbol_index += 1;
                }
                }
            }
            return target;
        }

        // Object spread accepts nullish sources, unlike object binding
        // patterns. Both share the same own-key snapshot and descriptor checks.
        fn fs_copy_literal_spread(target: Object, source_value: anyref) {
            if is_null_or_undefined(source_value) { return; }
            fs_copy_data_properties(target, source_value, fs_empty_array_elements);
        }

        fn fs_object_pattern_require(value: anyref) {
            if is_null_or_undefined(value) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot destructure null or undefined")));
            }
        }

        fn fs_object_rest_excluded(keys: AnyrefArray, key: anyref) -> i32 {
            let index: i32 = 0;
            while index < len!(keys) {
                if is_true(strict_equal(keys[index], key)) { return 1; }
                index += 1;
            }
            return 0;
        }

        fn fs_copy_object_rest(source: anyref, excluded: AnyrefArray) -> Object {
            let target: Object = create_object();
            fs_copy_data_properties(target, source, excluded);
            return target;
        }

        fn fs_copy_object_rest_empty(source: anyref) -> Object {
            let target: Object = create_object();
            fs_copy_data_properties(target, source, fs_empty_array_elements);
            return target;
        }

        // Object binding keys are converted once, before Get, and retained as
        // property keys (including Symbols) for the later rest exclusion.
        fn fs_destructure_get_property(source: anyref, key: anyref, excluded: AnyrefArray, index: i32) -> anyref {
            excluded[index] = key;
            return get_property_or_array_value(source, key);
        }

        // CopyDataProperties snapshots all own keys before invoking getters,
        // then checks the current descriptor for each non-excluded key.
        fn fs_copy_data_properties(target: Object, source_value: anyref, excluded: AnyrefArray) {
            let source: anyref = ToObject(source_value);
            let string_keys: StringArray = get_own_property_names(source);
            let symbol_keys: AnyrefArray = fs_empty_array_elements;
            let symbol_count: i32 = 0;
            let maybe_properties: Nullable<PropertyMap> = fs_existing_propertymap(source);
            if !ref_test!(maybe_properties, null) {
                let source_properties: PropertyMap = maybe_properties as PropertyMap;
                if !ref_test!(source_properties.interner, null) {
                    let interner: Interner = source_properties.interner as Interner;
                    symbol_count = interner.sym_size;
                    if symbol_count > 0 {
                        symbol_keys = [null; symbol_count];
                        let entries: SymPropertyEntriesArray = interner.sym_entries;
                        let index: i32 = 0;
                        while index < symbol_count {
                            symbol_keys[index] = (entries[index] as SymPropertyMapEntry).key;
                            index += 1;
                        }
                    }
                }
            }
            let index: i32 = 0;
            while index < len!(string_keys) {
                let string_key: String = string_keys[index] as String;
                if len!(excluded) == 0 {
                    if fs_is_own_enumerable_string(source, string_key) {
                        let value: anyref = get_property_or_array_value(source, string_key);
                        fs_define_literal_property(target, string_key, value);
                    }
                } else if !fs_object_rest_excluded(excluded, string_key) {
                    if fs_is_own_enumerable_string(source, string_key) {
                        let value: anyref = get_property_or_array_value(source, string_key);
                        fs_define_literal_property(target, string_key, value);
                    }
                }
                index += 1;
            }
            index = 0;
            while index < symbol_count {
                let symbol_key: Symbol = symbol_keys[index] as Symbol;
                if len!(excluded) == 0 {
                    let descriptor: Nullable<Property> = get_own_property_sym(source, symbol_key);
                    if !ref_test!(descriptor, null) {
                        if (descriptor as Property).flags & PROPERTY_ENUMERABLE != 0 {
                            let value: anyref = get_property_value_sym(source, symbol_key);
                            fs_define_literal_property(target, symbol_key, value);
                        }
                    }
                } else if !fs_object_rest_excluded(excluded, symbol_key) {
                    let descriptor: Nullable<Property> = get_own_property_sym(source, symbol_key);
                    if !ref_test!(descriptor, null) {
                        if (descriptor as Property).flags & PROPERTY_ENUMERABLE != 0 {
                            let value: anyref = get_property_value_sym(source, symbol_key);
                            fs_define_literal_property(target, symbol_key, value);
                        }
                    }
                }
                index += 1;
            }
        }

        fn Object_getPrototypeOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let target: anyref = ToObject(first_argument_or_null(arguments));
            let prototype: anyref = get_own_prototype(target);
            // The internal chain also uses a null reference for the terminal
            // prototype; JavaScript exposes it as the null primitive.
            if ref_test!(prototype, null) { let null_value: i31ref = 2 as i31ref; return null_value; }
            return prototype;
        }

        // The high bit of PropertyMap.identity is [[Extensible]]'s negation.
        // The remaining bits are reserved for Map/Set object identity hashes.
        // Nullable maps on arrays and promises mean "still extensible".
        fn fs_existing_propertymap(target: anyref) -> Nullable<PropertyMap> {
            if ref_test!(target, Object) { return (target as Object).properties; }
            if ref_test!(target, Array) { return (target as Array).properties; }
            if ref_test!(target, Function) {
                let properties: anyref = (target as Function).properties;
                if ref_test!(properties, PropertyMap) { return properties as PropertyMap; }
                return null;
            }
            if ref_test!(target, ArgumentsObject) { return (target as ArgumentsObject).properties; }
            if ref_test!(target, Promise) { return (target as Promise).properties; }
            if ref_test!(target, Generator) { return (target as Generator).properties; }
            if ref_test!(target, AsyncGenerator) { return (target as AsyncGenerator).properties; }
            if ref_test!(target, GlobalThis) { return (target as GlobalThis).properties; }
            return null;
        }
        fn fs_is_extensible(target: anyref) -> i32 {
            let map: Nullable<PropertyMap> = fs_existing_propertymap(target);
            if ref_test!(map, null) { return 1; }
            return (map as PropertyMap).identity >= 0;
        }
        fn fs_prevent_extensions(target: anyref) -> i32 {
            // Integer-indexed views of a resizable buffer cannot be made
            // non-extensible, including fixed-length or out-of-bounds views.
            if fs_is_uint8array(target) {
                let view: Uint8ArrayRecord = fs_uint8array_record(target);
                if fs_arraybuffer_record(view.buffer).resizable != 0 { return 0; }
            }
            let map: PropertyMap = fs_ensure_propertymap(target) as PropertyMap;
            map.identity = map.identity | (1 << 31);
            return 1;
        }
        fn Object_preventExtensions(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            if !is_object(target) { return target; }
            if !fs_prevent_extensions(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot prevent extensions")));
            }
            return target;
        }
        fn Object_isExtensible(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            if !is_object(target) { return new_boolean(0); }
            return new_boolean(fs_is_extensible(target));
        }

        // Integrity queries inspect descriptors, never their getters. Compact
        // named properties all have writable/configurable data attributes;
        // dense array elements have the same attributes until materialized.
        fn fs_is_frozen_descriptor(property: Property) -> i32 {
            if property.flags & PROPERTY_CONFIGURABLE != 0 { return 0; }
            if !ref_test!(property.value, AccessorMethod) && property.flags & PROPERTY_WRITABLE != 0 { return 0; }
            return 1;
        }

        fn fs_freeze_descriptor(property: Property) -> Property {
            if fs_is_frozen_descriptor(property) { return property; }
            let flags: i32 = property.flags & -5;
            if !ref_test!(property.value, AccessorMethod) {
                flags = flags & -2;
            }
            // Descriptors can be shared by internal property-map operations.
            // Replace rather than mutate a possibly shared record.
            return Property { value: property.value, flags: flags, key: property.key };
        }

        fn fs_seal_descriptor(property: Property) -> Property {
            if property.flags & PROPERTY_CONFIGURABLE == 0 { return property; }
            return Property { value: property.value, flags: property.flags & -5, key: property.key };
        }

        fn Object_freeze(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_apply_integrity(first_argument_or_null(arguments), 1);
        }
        fn Object_seal(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_apply_integrity(first_argument_or_null(arguments), 0);
        }
        fn fs_apply_integrity(target: anyref, frozen: i32) -> anyref {
            if !is_object(target) { return target; }

            // The Object-backed intrinsic Array.prototype is missing its
            // mandatory length descriptor; materialize that virtual own
            // property before applying integrity attributes.
            if ref_test!(target, Object) && !ref_test!(global_array_prototype, null) {
                if (target as Object) == (global_array_prototype as Object) {
                    let proto_map: PropertyMap = (target as Object).properties;
                    if ref_test!(propertymap_get(proto_map, data!("length")), null) {
                        propertymap_set(proto_map, data!("length"), Property { value: new_number(0), flags: PROPERTY_WRITABLE, key: 0 });
                    }
                }
            }
            if !fs_prevent_extensions(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot prevent extensions")));
            }
            // Fixed typed arrays become non-extensible before the first live
            // integer index rejects making its element nonwritable. No later
            // named or symbol properties have been touched at that point.
            if fs_is_uint8array(target) {
                if fs_uint8array_length(fs_uint8array_record(target)) > 0 {
                    throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot change integrity of a nonempty typed array")));
                }
            }
            let map: PropertyMap = fs_ensure_propertymap(target) as PropertyMap;
            if !ref_test!(map.shape, null) {
                let keys: I32Array = (map.shape as PropertyShape).keys;
                let values: PropertyValuesArray = map.values;
                let frozen_entries: PropertyEntriesArray = fs_empty_property_entries;
                if map.size != 0 { frozen_entries = [null; map.size]; }
                let i: i32 = 0;
                while i < map.size {
                    let flags: i32 = PROPERTY_ENUMERABLE;
                    if !frozen { flags = flags | PROPERTY_WRITABLE; }
                    frozen_entries[i] = Property { value: values[i], flags: flags, key: keys[i] };
                    i += 1;
                }
                map.entries = frozen_entries;
                map.shape = null;
                map.values = fs_empty_property_values;
            } else {
                let entries: PropertyEntriesArray = map.entries;
                let k: i32 = 0;
                while k < map.size {
                    if frozen { entries[k] = fs_freeze_descriptor(entries[k] as Property); }
                    else { entries[k] = fs_seal_descriptor(entries[k] as Property); }
                    k += 1;
                }
            }
            if !ref_test!(map.interner, null) {
                let cold: Interner = map.interner as Interner;
                let symbol_entries: SymPropertyEntriesArray = cold.sym_entries;
                let j: i32 = 0;
                while j < cold.sym_size {
                    let entry: SymPropertyMapEntry = symbol_entries[j] as SymPropertyMapEntry;
                    if frozen { entry.value = fs_freeze_descriptor(entry.value); }
                    else { entry.value = fs_seal_descriptor(entry.value); }
                    j += 1;
                }
            }
            if ref_test!(target, Array) {
                let array: Array = target as Array;
                if frozen { array.length_writable = 2; }
                else { array.length_writable = array.length_writable | 4; }
            }
            return target;
        }

        fn Object_isSealed(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            if !is_object(target) { return new_boolean(1); }
            if fs_is_extensible(target) { return new_boolean(0); }
            if ref_test!(target, Array) {
                let array: Array = target as Array;
                if array.length_writable & 6 == 0 {
                    let i: i32 = 0;
                    while i < array.length {
                        if is_array_element_available(array, i) { return new_boolean(0); }
                        i += 1;
                    }
                }
            }
            if fs_is_uint8array(target) {
                if fs_uint8array_length(fs_uint8array_record(target)) > 0 { return new_boolean(0); }
            }
            let maybe_map: Nullable<PropertyMap> = fs_existing_propertymap(target);
            if ref_test!(maybe_map, null) { return new_boolean(1); }
            let map: PropertyMap = maybe_map as PropertyMap;
            if !ref_test!(map.shape, null) {
                if map.size != 0 { return new_boolean(0); }
            } else {
                let entries: PropertyEntriesArray = map.entries;
                let i: i32 = 0;
                while i < map.size {
                    if (entries[i] as Property).flags & PROPERTY_CONFIGURABLE != 0 { return new_boolean(0); }
                    i += 1;
                }
            }
            if !ref_test!(map.interner, null) {
                let cold: Interner = map.interner as Interner;
                let symbol_entries: SymPropertyEntriesArray = cold.sym_entries;
                let j: i32 = 0;
                while j < cold.sym_size {
                    let entry: SymPropertyMapEntry = symbol_entries[j] as SymPropertyMapEntry;
                    if entry.value.flags & PROPERTY_CONFIGURABLE != 0 { return new_boolean(0); }
                    j += 1;
                }
            }
            return new_boolean(1);
        }

        fn Object_isFrozen(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            if !is_object(target) { return new_boolean(1); }
            if fs_is_extensible(target) { return new_boolean(0); }

            if ref_test!(target, Array) {
                let array: Array = target as Array;
                // Array.length is an own non-configurable data property.
                if (array.length_writable & 1) != 0 { return new_boolean(0); }
                if array.length_writable & 2 == 0 {
                    let i: i32 = 0;
                    while i < array.length {
                        if is_array_element_available(array, i) { return new_boolean(0); }
                        i += 1;
                    }
                }
            }
            // Integer-indexed elements of a nonempty typed array are writable
            // even though such a view can be non-extensible.
            if fs_is_uint8array(target) {
                if fs_uint8array_length(fs_uint8array_record(target)) > 0 { return new_boolean(0); }
            }

            let maybe_map: Nullable<PropertyMap> = fs_existing_propertymap(target);
            if ref_test!(maybe_map, null) { return new_boolean(1); }
            let map: PropertyMap = maybe_map as PropertyMap;
            // Array.prototype is currently Object-backed and its intrinsic
            // length may be absent. Never report a false success until that
            // descriptor exists; if explicitly represented, inspect it like
            // any other own data property.
            let needs_array_proto_length: i32 = 0;
            let saw_array_proto_length: i32 = 0;
            if ref_test!(target, Object) && !ref_test!(global_array_prototype, null) {
                if (target as Object) == (global_array_prototype as Object) { needs_array_proto_length = 1; }
            }
            if !ref_test!(map.shape, null) {
                if map.size != 0 { return new_boolean(0); }
            } else {
                let entries: PropertyEntriesArray = map.entries;
                let i: i32 = 0;
                while i < map.size {
                    let property: Property = entries[i] as Property;
                    if property.key == data!("length") { saw_array_proto_length = 1; }
                    if !fs_is_frozen_descriptor(property) { return new_boolean(0); }
                    i += 1;
                }
            }
            if needs_array_proto_length && !saw_array_proto_length { return new_boolean(0); }
            if !ref_test!(map.interner, null) {
                let cold: Interner = map.interner as Interner;
                let symbol_entries: SymPropertyEntriesArray = cold.sym_entries;
                let j: i32 = 0;
                while j < cold.sym_size {
                    let entry: SymPropertyMapEntry = symbol_entries[j] as SymPropertyMapEntry;
                    if !fs_is_frozen_descriptor(entry.value) { return new_boolean(0); }
                    j += 1;
                }
            }
            return new_boolean(1);
        }
        fn Reflect_preventExtensions(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            if !is_object(target) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Reflect target must be an object"))); }
            return new_boolean(fs_prevent_extensions(target));
        }
        fn Reflect_isExtensible(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            if !is_object(target) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Reflect target must be an object"))); }
            return new_boolean(fs_is_extensible(target));
        }

        fn Reflect_getPrototypeOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            if !is_object(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Reflect.getPrototypeOf requires an object")));
            }
            let prototype: anyref = get_own_prototype(target);
            // Internal null references represent the end of the prototype
            // chain; Reflect exposes the JavaScript null primitive instead.
            if ref_test!(prototype, null) { let null_value: i31ref = 2 as i31ref; return null_value; }
            return prototype;
        }

        fn Object_setPrototypeOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            let prototype: anyref = second_argument_or_null(arguments);
            if is_null_or_undefined(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot set prototype of null or undefined")));
            }
            if !is_null(prototype) && !is_object(prototype) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Prototype must be an object or null")));
            }
            if !is_object(target) { return target; }
            if !fs_set_prototype_checked(target, prototype) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot set prototype")));
            }
            return target;
        }

        fn Reflect_setPrototypeOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            let prototype: anyref = second_argument_or_null(arguments);
            if !is_object(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Reflect target must be an object")));
            }
            if !is_null(prototype) && !is_object(prototype) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Prototype must be an object or null")));
            }
            return new_boolean(fs_set_prototype_checked(target, prototype));
        }

        // CreateListFromArrayLike reads length once and indexed properties in
        // order. Keep the implementation limit before allocation/narrowing and
        // reuse the same dense-array/prototype-aware index reader as apply.
        fn fs_create_list_from_array_like(source: anyref) -> JSArgs {
            if !is_object(source) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("argumentsList must be an object")));
            }
            let mut length: f64;
            if ref_test!(source, Array) {
                length = (source as Array).length as f64;
            } else {
                let length_value: Number = ToIntegerOrInfinity(get_property_value(source, data!("length")));
                length = length_value.value;
            }
            if length > 65536.0 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("construct supports at most 65536 arguments")));
            }
            let size: i32 = 0;
            if length > 0.0 { size = length as i32; }
            let list: JSArgs = [null; size];
            let mut i: i32 = 0;
            while i < size {
                list[i] = fs_apply_get_index(source, i);
                i += 1;
            }
            return list;
        }

        fn Reflect_construct(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: Function = fs_require_constructor(first_argument_or_null(arguments));
            let new_target: Function = target;
            if len!(arguments) > 2 { new_target = fs_require_constructor(arguments[2]); }

            // Reflect.construct validates both constructors before observing
            // argumentsList. The newTarget prototype is read only after list
            // creation, as in the target's [[Construct]] path.
            let list: JSArgs = fs_create_list_from_array_like(second_argument_or_null(arguments));
            let intrinsic_target: Function = fs_unwrap_bound_constructor(target);
            // The Promise shim checks executor callability before
            // OrdinaryCreateFromConstructor. This Reflect.construct path must
            // do the same before reading an observable newTarget.prototype.
            // Bound arguments are considered in their nested prepend order.
            if fs_is_promise_shim(intrinsic_target) {
                let executor: anyref = fs_first_bound_argument(target, list);
                if !ref_test!(executor, Function) {
                    throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Promise executor")));
                }
            }
            if intrinsic_target == fs_object_constructor as Function && fs_same_constructor(target, new_target) == 0 {
                let prototype: anyref = fs_reflect_new_target_prototype(target, new_target);
                let object_result: Object = create_object();
                initialize_instance_prototype(object_result, prototype);
                return object_result;
            }
            if fs_is_intrinsic_constructor(intrinsic_target) && !fs_is_error_constructor(intrinsic_target) {
                // These intrinsic constructors allocate and return their own
                // result. Avoid a throwaway receiver object for that path.
                return call_function(target, null, list, create_function_metadata(new_target));
            }
            let instance: Object = create_object();
            // Error constructors initialize their receiver; ordinary
            // constructors use this same preinitialized receiver.
            let prototype: anyref = fs_reflect_new_target_prototype(target, new_target);
            if !is_object(prototype) { prototype = fs_intrinsic_default_prototype(intrinsic_target); }
            initialize_instance_prototype(instance, prototype);
            let result: anyref = call_function(target, instance, list, create_function_metadata(new_target));
            return constructor_result(result, instance);
        }

        fn Reflect_apply(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            // Callability is checked before CreateListFromArrayLike observes
            // the argument list, as required by Reflect.apply.
            if !ref_test!(target, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Reflect.apply target must be callable")));
            }
            let this_argument: anyref = null;
            if len!(arguments) > 1 { this_argument = arguments[1]; }
            let argument_source: anyref = null;
            if len!(arguments) > 2 { argument_source = arguments[2]; }
            let argument_list: JSArgs = fs_create_list_from_array_like(argument_source);
            return fs_call_explicit(target as Function, this_argument, argument_list, null);
        }

        fn JAWSM_Call3_invoke(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let entries: EntriesArray = scope.entries;
            let call: Call3Record = entries[0] as Call3Record;
            return fs_call_explicit(call.target, call.this_argument, arguments, null);
        }

        fn JAWSM_CreateCall3(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            if len!(arguments) == 0 || !ref_test!(arguments[0], Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Callback is not callable")));
            }
            let target: Function = arguments[0] as Function;
            let this_argument: anyref = null;
            if len!(arguments) > 1 { this_argument = arguments[1]; }
            let record: Call3Record = Call3Record { target: target, this_argument: this_argument };
            let closure_scope: Scope = new_scope(null);
            closure_scope.entries = [record; 1];
            let closure: Function = fs_nonconstructible_without_prototype(
                new_function(closure_scope, JAWSM_Call3_invoke, null));
            return closure;
        }


        fn Object_isPrototypeOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let current: anyref = first_argument_or_null(arguments);
            // Check the argument before coercing the receiver: even nullish
            // receivers return false when the argument is primitive.
            if !is_object(current) { return new_boolean(0); }
            let prototype: anyref = ToObject(this);
            while is_object(current) {
                current = get_own_prototype(current);
                if ref_test!(current, null) { return new_boolean(0); }
                if fs_same_prototype_object(current, prototype) { return new_boolean(1); }
            }
            return new_boolean(0);
        }

        fn Object_toString(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            if ref_test!(this, null) { return new_static_string(data!("[object Undefined]"), 18); }
            if ref_test!(this, i31ref) {
                if this as i31ref as i32 == 2 { return new_static_string(data!("[object Null]"), 13); }
            }
            let builtin: anyref = new_static_string(data!("Object"), 6);
            if ref_test!(this, Array) { builtin = new_static_string(data!("Array"), 5); }
            else if ref_test!(this, Function) { builtin = new_static_string(data!("Function"), 8); }
            else if ref_test!(this, ArgumentsObject) { builtin = new_static_string(data!("Arguments"), 9); }
            else if ref_test!(this, Number) { builtin = new_static_string(data!("Number"), 6); }
            else if ref_test!(this, String) || ref_test!(this, StaticString) { builtin = new_static_string(data!("String"), 6); }
            else if is_boolean(this) { builtin = new_static_string(data!("Boolean"), 7); }
            else if ref_test!(this, Object) {
                let inner: anyref = (this as Object).value;
                if fs_is_error(this) { builtin = new_static_string(data!("Error"), 5); }
                else if is_boolean(inner) { builtin = new_static_string(data!("Boolean"), 7); }
                else if ref_test!(inner, Number) { builtin = new_static_string(data!("Number"), 6); }
                else if ref_test!(inner, String) || ref_test!(inner, StaticString) { builtin = new_static_string(data!("String"), 6); }
            }
            // Get is specified on ToObject(this). Property lookup on primitive
            // data properties can skip boxing, but an inherited getter must
            // observe the boxed receiver mandated by the algorithm.
            let tag: anyref = null;
            let property: Nullable<Property> = get_property_sym(this, symbol_to_string_tag as Symbol);
            if !ref_test!(property, null) {
                let receiver: anyref = this;
                let value: anyref = (property as Property).value;
                if !is_object(this) && ref_test!(value, AccessorMethod) {
                    if !ref_test!((value as AccessorMethod).get, null) { receiver = ToObject(this); }
                }
                tag = get_value_of_property(property, receiver);
            }
            if ref_test!(tag, String) || ref_test!(tag, StaticString) { builtin = tag; }

            let tag_string: String = ToString(builtin);
            if tag_string.length > 2147483638 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid string length")));
            }
            let result_length: i32 = 9 + tag_string.length;
            let result_data: I32Array = [0; result_length];
            let prefix_offset: i32 = data!("[object ");
            let mut i: i32 = 0;
            while i < 8 {
                result_data[i] = memory::<u16>[prefix_offset + i * 2];
                i += 1;
            }
            array_copy(I32Array, I32Array, result_data, 8, tag_string.data, 0, tag_string.length);
            result_data[result_length - 1] = 93;
            return String { data: result_data, length: result_length };
        }

        fn Object_toLocaleString(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            // Invoke performs GetV for primitive receivers, then calls the
            // retrieved method with the original this value.
            let method: anyref = get_property_value(this, data!("toString"));
            if !ref_test!(method, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("toString is not callable")));
            }
            return call_function(method as Function, this, create_arguments_0(), null);
        }

        fn Array_isArray(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let result: i31ref;
            let value: anyref = first_argument_or_null(arguments);
            if ref_test!(value, Array) {
                result = 1 as i31ref;
                return result;
            }
            // The intrinsic Array.prototype currently uses Object storage, but
            // its observable IsArray result is true.
            if ref_test!(value, Object) && !ref_test!(global_array_prototype, null) {
                if (value as Object) == (global_array_prototype as Object) {
                    result = 1 as i31ref;
                    return result;
                }
            }

            result = 0 as i31ref;
            return result;
        }

        fn Array_indexOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = ToObject(this);
            let length: i64 = 0 as i64;
            if ref_test!(target, Array) { length = (target as Array).length as i64; }
            else { length = (LengthOfArrayLike(target).value) as i64; }
            if length <= (0 as i64) { return new_number(-1 as f64); }
            let index: i64 = 0 as i64;
            if len!(arguments) >= 2 {
                let from: f64 = ToIntegerOrInfinity(arguments[1]).value;
                if from >= (length as f64) { return new_number(-1 as f64); }
                if from >= (0 as f64) { index = from as i64; }
                else {
                    let relative: f64 = (length as f64) + from;
                    if relative > (0 as f64) { index = relative as i64; }
                }
            }
            let search: anyref = first_argument_or_null(arguments);
            while index < length {
                let handled: i32 = 0;
                if ref_test!(target, Array) {
                    let array: Array = target as Array;
                    if index < (array.length as i64) {
                        let values: AnyrefArray = array.array;
                        let value: anyref = values[index as i32];
                        if !is_empty(value) {
                            if strict_equal(value, search) as i32 != 0 { return new_number(index as f64); }
                            handled = 1;
                        } else if fs_array_plain_hole_safe(array) { handled = 1; }
                    }
                }
                if !handled {
                    let key: String = NumberToString(new_number(index as f64), 10);
                    if fs_has_property_key(target, key) {
                        let value: anyref = get_property_value_str(target, key);
                        if strict_equal(value, search) as i32 != 0 { return new_number(index as f64); }
                    }
                }
                index += 1 as i64;
            }
            return new_number(-1 as f64);
        }

        fn Array_lastIndexOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = ToObject(this);
            let length: i64 = 0 as i64;
            if ref_test!(target, Array) { length = (target as Array).length as i64; }
            else { length = (LengthOfArrayLike(target).value) as i64; }
            if length <= (0 as i64) { return new_number(-1 as f64); }
            let index: i64 = length - (1 as i64);
            if len!(arguments) >= 2 {
                let from: f64 = ToIntegerOrInfinity(arguments[1]).value;
                if from >= (0 as f64) {
                    if from < (index as f64) { index = from as i64; }
                } else {
                    let relative: f64 = (length as f64) + from;
                    if relative < (0 as f64) { return new_number(-1 as f64); }
                    index = relative as i64;
                }
            }
            let search: anyref = first_argument_or_null(arguments);
            while index >= (0 as i64) {
                let handled: i32 = 0;
                if ref_test!(target, Array) {
                    let array: Array = target as Array;
                    if index < (array.length as i64) {
                        let values: AnyrefArray = array.array;
                        let value: anyref = values[index as i32];
                        if !is_empty(value) {
                            if strict_equal(value, search) as i32 != 0 { return new_number(index as f64); }
                            handled = 1;
                        } else if fs_array_plain_hole_safe(array) { handled = 1; }
                    }
                }
                if !handled {
                    let key: String = NumberToString(new_number(index as f64), 10);
                    if fs_has_property_key(target, key) {
                        let value: anyref = get_property_value_str(target, key);
                        if strict_equal(value, search) as i32 != 0 { return new_number(index as f64); }
                    }
                }
                index -= 1 as i64;
            }
            return new_number(-1 as f64);
        }

        fn Array_from(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let array: anyref = first_argument_or_null(arguments);
            let constructor: anyref = null;
            if ref_test!(this, Function) {
                let candidate: Function = this as Function;
                if candidate.builtin & 2 == 0 { constructor = candidate; }
            }
            return array_from(array, constructor, arguments);
        }

        // Array.of creates one element per argument (unlike Array's
        // single-number constructor form) and honors a constructor receiver.
        // Reuse Array.from's existing constructor path and CreateDataProperty
        // helper so custom constructors, descriptors, and array fast paths
        // keep the same behavior as the other array creation builtins.
        fn Array_of(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let constructor: anyref = null;
            if fs_is_constructor(this) { constructor = this; }
            let length: i32 = len!(arguments);
            let result: anyref = fs_array_from_construct(constructor, create_arguments_1(new_number(length as f64)));
            let index: i32 = 0;
            while index < length {
                fs_array_from_create_property(result, index as f64, arguments[index]);
                index += 1;
            }
            // Array.of performs an observable [[Set]] of "length" after all
            // indexed CreateDataProperty operations, even when Construct
            // returned a plain object (or an accessor-backed length).
            // A fresh result from the exact intrinsic Array constructor is
            // already created with this length, and the element writes above
            // cannot run user code on that ordinary array. The final Set is
            // therefore a no-op there; retain the generic operation for every
            // custom/bound constructor and every non-fresh or unusual result.
            let skip_length_set: i32 = 0;
            let intrinsic_array_constructor: i32 = 0;
            if ref_test!(constructor, null) {
                intrinsic_array_constructor = 1;
            } else if ref_test!(constructor, Function) {
                let selected_constructor: Function = constructor as Function;
                if selected_constructor == fs_array_constructor as Function {
                    intrinsic_array_constructor = 1;
                }
            }
            if ref_test!(result, Array) && intrinsic_array_constructor != 0 {
                let array: Array = result as Array;
                let intrinsic_prototype_matches: i32 = 0;
                if !ref_test!(global_array_prototype, null) {
                    if ref_test!(array.own_prototype, Object) {
                        let intrinsic_prototype: Object = global_array_prototype as Object;
                        let result_prototype: Object = array.own_prototype as Object;
                        if result_prototype == intrinsic_prototype { intrinsic_prototype_matches = 1; }
                    }
                }
                if ref_test!(array.properties, null) &&
                    intrinsic_prototype_matches != 0 &&
                    array.length_writable == 1 && array.length == length {
                    skip_length_set = 1;
                }
            }
            if !skip_length_set { fs_array_from_set_length(result, length as f64); }
            return result;
        }

        fn array_from(array: anyref, constructor: anyref, arguments: JSArgs) -> anyref {
            let mapper: anyref = null;
            let mapper_this: anyref = null;
            if len!(arguments) > 1 {
                mapper = arguments[1];
                if !ref_test!(mapper, null) && !ref_test!(mapper, Function) {
                    throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Array.from mapper must be callable")));
                }
            }
            if len!(arguments) > 2 { mapper_this = arguments[2]; }
            if is_null_or_undefined(array) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Array.from requires an array-like or iterable object")));
            }
            let iterator_method: anyref = get_property_value_sym(array, symbol_iterator as Symbol);
            if !is_null_or_undefined(iterator_method) {
                if !ref_test!(iterator_method, Function) {
                    throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Symbol.iterator is not callable")));
                }
                // Keep the exact intrinsic fast path after observable @@iterator
                // lookup. Mutated next methods and custom constructors fall
                // through to the general iterator algorithm below.
                if ref_test!(array, Array) {
                    if ref_test!(constructor, Function) && ref_test!(mapper, null) {
                        let intrinsic_array: Function = fs_array_constructor as Function;
                        let array_constructor: Function = constructor as Function;
                        let values_builtin: Function = global_array_values as Function;
                        let iterator_function: Function = iterator_method as Function;
                        if array_constructor == intrinsic_array && iterator_function == values_builtin {
                            let next_builtin: Function = global_array_iterator_next as Function;
                            let iterator_next: Nullable<Property> = get_own_property(global_array_iterator_prototype as Object, data!("next"));
                            let default_next: i32 = 0;
                            if !ref_test!(iterator_next, null) {
                                let property: Property = iterator_next as Property;
                                if ref_test!(property.value, Function) {
                                    let property_function: Function = property.value as Function;
                                    if property_function == next_builtin { default_next = 1; }
                                }
                            }
                            let source: Array = array as Array;
                            if default_next != 0 && source.length >= 16 {
                                if fs_array_dense_plain(source) { return clone_array(source); }
                            }
                        }
                    }
                }
                let result: anyref = fs_array_from_construct(constructor, create_arguments_0());
                let iterator: anyref = call_function(iterator_method as Function, array, create_arguments_0(), null);
                if !is_object(iterator) {
                    throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator is not an object")));
                }
                let next_method: anyref = get_property_value(iterator, data!("next"));
                if !ref_test!(next_method, Function) {
                    throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator next is not callable")));
                }
                let mut index: f64 = 0.0;
                while 1 {
                    let step: anyref = call_function(next_method as Function, iterator, create_arguments_0(), null);
                    if !is_object(step) {
                        throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator result is not an object")));
                    }
                    let done: anyref = get_property_value(step, data!("done"));
                    if is_true(ToBoolean(done)) { break; }
                    let value: anyref = get_property_value(step, data!("value"));
                    if index >= SAFE_INTEGER {
                        try {
                            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Array.from index exceeds the maximum safe integer")));
                        } catch(JSException, exception: anyref) {
                            fs_iterator_close(iterator, 1);
                            throw!(JSException, exception);
                        }
                    }
                    let mapped: anyref = value;
                    if ref_test!(mapper, Function) {
                        try {
                            mapped = call_function(mapper as Function, mapper_this, create_arguments_2(value, new_number(index)), null);
                            fs_array_from_create_property(result, index, mapped);
                        } catch(JSException, exception: anyref) {
                            fs_iterator_close(iterator, 1);
                            throw!(JSException, exception);
                        }
                    } else {
                        try {
                            fs_array_from_create_property(result, index, mapped);
                        } catch(JSException, exception: anyref) {
                            fs_iterator_close(iterator, 1);
                            throw!(JSException, exception);
                        }
                    }
                    index += 1.0;
                }
                fs_array_from_set_length(result, index);
                return result;
            }

            let target: anyref = ToObject(array);
            let length: f64 = LengthOfArrayLike(target).value;
            let result: anyref = fs_array_from_construct(constructor, create_arguments_1(new_number(length)));
            let mut index: f64 = 0.0;
            while index < length {
                let key: String = NumberToString(new_number(index), 10);
                let value: anyref = get_property_value_str(target, key);
                let mapped: anyref = value;
                if ref_test!(mapper, Function) {
                    mapped = call_function(mapper as Function, mapper_this, create_arguments_2(value, new_number(index)), null);
                }
                fs_array_from_create_property(result, index, mapped);
                index += 1.0;
            }
            fs_array_from_set_length(result, length);
            return result;
        }

        fn fs_array_from_construct(constructor: anyref, arguments: JSArgs) -> anyref {
            let target: Function = fs_array_constructor as Function;
            if ref_test!(constructor, Function) { target = constructor as Function; }
            let intrinsic: Function = fs_unwrap_bound_constructor(target);
            if fs_is_intrinsic_constructor(intrinsic) {
                return call_function(target, null, arguments, create_function_metadata(target));
            }
            let instance: Object = create_object();
            let prototype: anyref = fs_reflect_new_target_prototype(target, target);
            if !is_object(prototype) { prototype = fs_intrinsic_default_prototype(intrinsic); }
            initialize_instance_prototype(instance, prototype);
            let returned: anyref = call_function(target, instance, arguments, create_function_metadata(target));
            return constructor_result(returned, instance);
        }

        fn fs_array_from_create_property(target: anyref, index: f64, value: anyref) {
            if ref_test!(target, Array) {
                let array: Array = target as Array;
                if ref_test!(array.properties, null) && array.length_writable & 6 == 0 && index >= 0.0 && index < 2147483647.0 && index == trunc!(index) {
                    let element_index: i32 = index as i32;
                    if element_index < array.length {
                        let elements: AnyrefArray = array.array;
                        if !is_empty(elements[element_index]) {
                            elements[element_index] = value;
                            return;
                        }
                        if fs_is_extensible(target) {
                            elements[element_index] = value;
                            return;
                        }
                        throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Array.from could not define an element")));
                    }
                    if (array.length_writable & 1) != 0 && fs_is_extensible(target) {
                        array_set_length(array, element_index + 1);
                        let elements: AnyrefArray = array.array;
                        elements[element_index] = value;
                        return;
                    }
                    throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Array.from could not define an element")));
                }
                if index >= 2147483647.0 {
                    throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Array.from index exceeds the runtime array limit")));
                }
            }
            let key: String = NumberToString(new_number(index), 10);
            let success: i32 = fs_apply_property_descriptor(target, key, 1, 1, 1, 1, 1, value, 1, 1, 0, null, 0, null);
            if !success {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Array.from could not define an element")));
            }
        }

        fn fs_array_from_set_length(target: anyref, length: f64) {
            let success: i32 = fs_reflect_set(target, create_string_from_array("length"), new_number(length), target);
            if !success {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Array.from could not set length")));
            }
        }

        fn fs_array_dense_plain(array: Array) -> i32 {
            if !ref_test!(array.properties, null) { return 0; }
            let values: AnyrefArray = array.array;
            let i: i32 = 0;
            while i < array.length {
                if is_empty(values[i]) { return 0; }
                i += 1;
            }
            return 1;
        }

        fn clone_array(array: Array) -> Array {
            let empty: i31ref = 3 as i31ref;
            let new_array: AnyrefArray = fs_empty_array_elements;
            if array.length > 0 { new_array = [empty; array.length | 3]; }

            array_copy(AnyrefArray, AnyrefArray, new_array, 0, array.array, 0, array.length);

            return Array {
                array: new_array,
                length: array.length,
                length_writable: 1,
                properties: null,
                own_prototype: global_array_prototype
            };
        }

        fn create_empty_array() -> Array {
            return create_array(0);
        }

        fn Array_at(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = ToObject(this);
            // Array.prototype.at is generic: LengthOfArrayLike reads length
            // once, before the index conversion can run user code.
            let length: f64 = LengthOfArrayLike(target).value;
            let relative: f64 = ToIntegerOrInfinity(first_argument_or_null(arguments)).value;
            if relative == f64::INFINITY || relative == f64::NEG_INFINITY { return null; }
            let position: f64 = relative;
            if relative < 0.0 { position = length + relative; }
            if position < 0.0 || position >= length { return null; }
            // Preserve generic property lookup (including inherited indexed
            // getters and sparse-array prototypes) without copying the array.
            return fs_get_numeric_index(target, position);
        }

        fn Array_toReversed(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = ToObject(this);
            // Length is observed once, then each source property is read from
            // the end toward the start. The fresh array is written directly so
            // inherited numeric setters on Array.prototype are never invoked.
            let length_value: f64 = LengthOfArrayLike(target).value;
            // ToLength is at most 2^53 - 1, so first convert to i64 (which is
            // representable) and check the runtime Array allocation limit
            // before narrowing to i32. A direct f64-to-i32 conversion traps
            // at 2^31 even when the following branch intends to throw.
            let length_wide: i64 = length_value as i64;
            if length_wide >= (2147483647 as i64) {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Array-like length is too large")));
            }
            let length: i32 = length_wide as i32;
            let result: Array = create_array(length);
            let output: AnyrefArray = result.array;
            let index: i32 = 0;
            while index < length {
                output[index] = fs_get_numeric_index(target, (length - index - 1) as f64);
                index += 1;
            }
            return result;
        }

        fn Array_join(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let target: anyref = ToObject(this);
            // join is array-like, not iterable: snapshot length once, then get
            // each indexed property only after separator coercion.
            let length_value: f64 = LengthOfArrayLike(target).value;
            if length_value > 2147483647.0 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Array-like length is too large")));
            }
            let length: i32 = length_value as i32;

            let maybe_separator: anyref = first_argument_or_null(arguments);
            let separator: String = create_empty_string();
            if ref_test!(maybe_separator, null) {
                separator = create_string_from_array(",");
            } else {
                separator = ToString(maybe_separator);
            }
            let separator_length: i32 = separator.length;
            let separator_data: I32Array = separator.data;
            let strings: StringArray = [null; length];
            let new_data: I32Array;
            let mut i: i32 = 0;
            let mut j: i32 = 0;
            let mut k: i32 = 0;
            let mut str: String = create_empty_string();
            let mut element: anyref;
            let mut result_length: i32 = 0;
            let mut str_length: i32;
            let mut str_data: I32Array;

            // TODO: this should delegate to join() in the future
            while i < length {
                // Each Get occurs after separator coercion and observes live
                // indexed properties, while the iteration bound stays fixed.
                let dense: i32 = 0;
                if ref_test!(target, Array) { dense = ref_test!((target as Array).properties, null); }
                if dense {
                    element = get_array_element(target, i);
                } else {
                    element = get_property_value_str(target, NumberToString(new_number(i as f64), 10));
                }
                if is_null_or_undefined(element) {
                    str = create_empty_string();
                } else {
                    str = ToString(element);
                }
                strings[i] = str;
                result_length += str.length;
                i += 1;
            }

            // separators
            if length > 0 {
                result_length += (length - 1) * separator_length;
            }
            new_data = [0; result_length];

            i = 0;
            // i - strings index
            // j - str_data index
            // k - result string index
            while i < length {
                j = 0;
                str = strings[i] as String;
                str_length = str.length;
                str_data = str.data;
                while j < str_length {
                    new_data[k] = str_data[j];
                    j += 1;
                    k += 1;
                }

                j = 0;
                if i != length - 1 {
                    while j < separator_length {
                        new_data[k] = separator_data[j];
                        k += 1;
                        j += 1;
                    }
                }

                i += 1;
            }

            return String {
                data: new_data,
                length: result_length,
            };
        }

        fn Array_toString(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return Array_join(scope, this, create_arguments_1(create_string_from_array(",")), meta);
        }

        fn JAWSM_ToString(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return ToString(first_argument_or_null(arguments));
        }

        fn ToString(target: anyref) -> String {
            if ref_test!(target, String) {
                return target as String;
            } else if ref_test!(target, StaticString) {
                return convert_static_string_to_string(target as StaticString);
            } else if ref_test!(target, null) {
                return create_string_from_array("undefined");
            } else if is_primitive(target) {
                if ref_test!(target, BigInt) {
                    return BigIntToString(target as BigInt, 10);
                } else if ref_test!(target, Number) {
                    return NumberToString(target as Number, 10);
                } else if ref_test!(target, i31ref) {
                    let v: i32 = target as i31ref as i32;

                    if v == 0 {
                        return create_string_from_array("false");
                    } else if v == 1 {
                        return create_string_from_array("true");
                    } else if v == 2 {
                        return create_string_from_array("null");
                    } else if v == 3 {
                        return create_string_from_array("empty");
                    }
                }
            } else {
                let result: anyref = ToPrimitive(target, TO_PRIMITIVE_STRING);

                if !is_object(result) {
                    return ToString(result);
                }

                let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot convert object to primitive value"));
                throw!(JSException, error);
            }

            let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot convert object to primitive value"));
            throw!(JSException, error);
        }

        fn NumberToString(number: Number, radix: i32) -> String {
            let written_length: i32 = number_to_string_memory(number.value, radix, free_memory_offset);
            return memory_to_string(free_memory_offset, written_length);
        }

        fn ToBigInt(target: anyref) -> BigInt {
            if ref_test!(target, BigInt) {
                return target as BigInt;
            }

            let str: String = string_trim(ToString(target));
            let str_data: I32Array = str.data;
            let str_len: i32 = len!(str_data);
            let mut valid: i32 = 1;
            let mut i: i32 = 0;
            let mut negative: i32 = 0;
            let mut base: i32 = 10;
            let mut c: i32;
            let digits_start: i32 = 0;
            let result: I32Array;

            if str_len == 0 {
                return BigInt {
                    negative: 0,
                    digits: [0; 0],
                };
            }

            if str_data[i] == '+' { i = 1; }
            if str_data[0] == '-' {
                i = 1;
                negative = 1;
            }

            if i == 0 && str_len >= 3 && str_data[0] == '0' {
                if str_data[i+1] == 'x' || str_data[i+1] == 'X' {
                    base = 16;
                    i += 2;
                }
 else if str_data[i+1] == 'o' || str_data[i+1] == 'O' {
                    base = 8;
                    i += 2;
                }
 else if str_data[i+1] == 'b' || str_data[i+1] == 'B' {
                    base = 2;
                    i += 2;
                }
            }

            digits_start = i;
            if str_len - i > 0 {
                while i < str_len {
                    c = str_data[i];
                    if c >= '0' && c <= '9' { c = c - '0'; }
                    else if c >= 'a' && c <= 'f' { c = c - 'a' + 10; }
                    else if c >= 'A' && c <= 'F' { c = c - 'A' + 10; }
                    else { c = 99; }
                    if c >= base {
                        valid = 0;
                        break;
                    }

                    i += 1;
                }
            } else {
                valid = 0;
            }

            if !valid {
                let error: anyref = create_error(data!("SyntaxError"), add_strings(add_strings(create_string_from_array("Cannot convert "), str), create_string_from_array(" to a BigInt")));
                throw!(JSException, error);
            }

            i = digits_start;
            result = [0; str_len - i];
            while i < str_len {
                c = str_data[i];
                if c >= '0' && c <= '9' { c = c - '0'; }
                else if c >= 'a' && c <= 'f' { c = c - 'a' + 10; }
                else { c = c - 'A' + 10; }
                result[i - digits_start] = c;
                i += 1;
            }

            return bigint_from_digits(result, base, negative);
        }

        // StringToBigInt is non-throwing for Abstract Equality: an invalid
        // string simply compares unequal. Keep this parser on the uncommon
        // BigInt/string path so ordinary equality does not allocate.
        fn fs_try_string_to_bigint(target: anyref) -> Nullable<BigInt> {
            let str: String = string_trim(ToString(target));
            let chars: I32Array = str.data;
            let length: i32 = len!(chars);
            if length == 0 { return fs_zero_bigint; }

            let mut index: i32 = 0;
            let mut negative: i32 = 0;
            let mut base: i32 = 10;
            let mut signed: i32 = 0;
            if chars[index] == '+' { signed = 1; index += 1; }
            else if chars[index] == '-' { signed = 1; negative = 1; index += 1; }

            // Non-decimal prefixes are permitted only without a sign.
            if signed == 0 && length >= 2 && chars[0] == '0' {
                if chars[1] == 'x' || chars[1] == 'X' { base = 16; index = 2; }
                else if chars[1] == 'o' || chars[1] == 'O' { base = 8; index = 2; }
                else if chars[1] == 'b' || chars[1] == 'B' { base = 2; index = 2; }
            }
            if index >= length { return null; }

            let digits: I32Array = [0; length - index];
            let mut cursor: i32 = index;
            while cursor < length {
                let character: i32 = chars[cursor];
                let digit: i32;
                if character >= '0' && character <= '9' { digit = character - '0'; }
                else if character >= 'a' && character <= 'f' { digit = character - 'a' + 10; }
                else if character >= 'A' && character <= 'F' { digit = character - 'A' + 10; }
                else { return null; }
                if digit >= base { return null; }
                digits[cursor - index] = digit;
                cursor += 1;
            }
            return bigint_from_digits(digits, base, negative);
        }

        // Abstract ToBigInt differs from the BigInt() constructor: booleans
        // and BigInt primitives are accepted, strings are parsed, while Number
        // and Symbol primitives are rejected after object-to-primitive.
        fn fs_to_bigint_abstract(target: anyref) -> BigInt {
            let primitive: anyref = ToPrimitive(target, TO_PRIMITIVE_NUMBER);
            if ref_test!(primitive, BigInt) { return primitive as BigInt; }
            if is_true(primitive) { return fs_one_bigint; }
            if is_false(primitive) { return fs_zero_bigint; }
            if is_string(primitive) { return ToBigInt(primitive); }
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot convert value to a BigInt")));
            return fs_zero_bigint;
        }

        fn fs_bigint_bit_length(value: BigInt) -> i64 {
            let digits: I32Array = value.digits;
            let length: i32 = len!(digits);
            if length == 0 { return 0 as i64; }
            let mut high: i32 = digits[length - 1];
            let mut high_bits: i32 = 0;
            while high != 0 { high = high >> 1; high_bits += 1; }
            return (length - 1) as i64 * 24 + high_bits as i64;
        }

        fn fs_bigint_is_power_of_two_at(value: BigInt, exponent: i64) -> i32 {
            let digits: I32Array = value.digits;
            let length: i32 = len!(digits);
            if exponent < 0 { return 0; }
            let limb_index: i64 = exponent / 24;
            if limb_index != (length - 1) as i64 { return 0; }
            let bit_index: i32 = (exponent % 24) as i32;
            if digits[limb_index as i32] != (1 << bit_index) { return 0; }
            let i: i32 = 0;
            while i < length - 1 { if digits[i] != 0 { return 0; } i += 1; }
            return 1;
        }

        fn fs_bigint_get_bit(value: BigInt, bit_index: i64) -> i32 {
            if bit_index < 0 { return 0; }
            let digits: I32Array = value.digits;
            let limb_index: i64 = bit_index / 24;
            if limb_index >= len!(digits) as i64 { return 0; }
            let digit: i32 = digits[limb_index as i32];
            return (digit >> ((bit_index % 24) as i32)) & 1;
        }

        fn fs_bigint_trailing_zero_bits(value: BigInt) -> i64 {
            let digits: I32Array = value.digits;
            let length: i32 = len!(digits);
            let mut index: i32 = 0;
            let mut zero_bits: i64 = 0;
            while index < length {
                let mut digit: i32 = digits[index];
                if digit == 0 {
                    zero_bits += 24;
                } else {
                    while (digit & 1) == 0 { digit = digit >> 1; zero_bits += 1; }
                    return zero_bits;
                }
                index += 1;
            }
            return zero_bits;
        }

        fn fs_bigint_twos_sign_bit(value: BigInt, bits: i64) -> i32 {
            let index: i64 = bits - 1;
            let source_bit: i32 = fs_bigint_get_bit(value, index);
            if value.negative == 0 { return source_bit; }
            if index <= fs_bigint_trailing_zero_bits(value) { return source_bit; }
            return 1 - source_bit;
        }

        // The high-width path first scans the transformed result's actual
        // significant limbs, then allocates only its compact representation.
        // This preserves tiny modulo results for enormous bit counts while
        // bounding both peak scratch and retained result storage.
        fn fs_bigint_compact_mod_result(value: BigInt, bits: i64, negate: i32, negative: i32) -> BigInt {
            let limb_count: i32 = ((bits + 23) / 24) as i32;
            let remainder: i32 = (bits % 24) as i32;
            let mut top_mask: i32 = 16777215;
            if remainder != 0 { top_mask = (1 << remainder) - 1; }
            let source_digits: I32Array = value.digits;
            let source_length: i32 = len!(source_digits);
            if source_length < limb_count {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt result exceeds runtime allocation limit")));
            }
            let mut carry: i32 = 1;
            let mut used: i32 = 0;
            let mut i: i32 = 0;
            while i < limb_count {
                let digit: i32 = source_digits[i];
                let mut result_digit: i32 = 0;
                if negate != 0 {
                    let complemented: i32 = 16777215 - digit + carry;
                    result_digit = complemented & 16777215;
                    carry = complemented >> 24;
                } else { result_digit = digit; }
                let mut masked_digit: i32 = result_digit;
                if i == limb_count - 1 { masked_digit = result_digit & top_mask; }
                if masked_digit != 0 { used = i + 1; }
                i += 1;
            }
            if used == 0 { return fs_zero_bigint; }
            if used > 524288 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt result exceeds runtime allocation limit")));
            }
            let digits: I32Array = [0; used];
            carry = 1;
            i = 0;
            while i < used {
                let digit: i32 = source_digits[i];
                if negate != 0 {
                    let complemented: i32 = 16777215 - digit + carry;
                    digits[i] = complemented & 16777215;
                    carry = complemented >> 24;
                } else { digits[i] = digit; }
                if i == limb_count - 1 { digits[i] = digits[i] & top_mask; }
                i += 1;
            }
            return BigInt { negative: negative, digits: digits };
        }

        // A negative result modulo 2^bits is normally full-width. This check
        // lets huge requests that are exact multiples return zero without
        // allocating a width-sized digit array.
        fn fs_bigint_low_bits_are_zero(value: BigInt, bits: i64) -> i32 {
            let digits: I32Array = value.digits;
            let length: i32 = len!(digits);
            let full_limbs: i64 = bits / 24;
            let remainder: i32 = (bits % 24) as i32;
            if full_limbs >= length as i64 { return 0; }
            let limit: i32 = full_limbs as i32;
            let i: i32 = 0;
            while i < limit { if digits[i] != 0 { return 0; } i += 1; }
            if remainder != 0 {
                let mask: i32 = (1 << remainder) - 1;
                if (digits[limit] & mask) != 0 { return 0; }
            }
            return 1;
        }

        // Truncate through a bounded, single result array. The representation
        // is little-endian base 2^24; negative inputs are converted to fixed-
        // width two's complement before optional signed interpretation.
        fn fs_bigint_as_n(value: BigInt, bits: i64, is_signed: i32) -> BigInt {
            if bits == 0 { return fs_zero_bigint; }
            let bit_length: i64 = fs_bigint_bit_length(value);
            if is_signed == 0 {
                if value.negative == 0 && bit_length <= bits { return value; }
                if value.negative != 0 && bits > 12582912 && fs_bigint_low_bits_are_zero(value, bits) != 0 {
                    return fs_zero_bigint;
                }
            } else {
                if value.negative == 0 && bit_length < bits { return value; }
                if value.negative != 0 {
                    if bit_length < bits || (bit_length == bits && fs_bigint_is_power_of_two_at(value, bits - 1) != 0) {
                        return value;
                    }
                }
            }

            if bits > 12582912 {
                if is_signed == 0 {
                    if value.negative != 0 && bit_length < bits {
                        throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt result exceeds runtime allocation limit")));
                    }
                    return fs_bigint_compact_mod_result(value, bits, value.negative, 0);
                }
                let twos_sign: i32 = fs_bigint_twos_sign_bit(value, bits);
                let mut negate: i32 = 0;
                if (value.negative != 0 && twos_sign == 0) || (value.negative == 0 && twos_sign != 0) {
                    negate = 1;
                }
                return fs_bigint_compact_mod_result(value, bits, negate, twos_sign);
            }

            // Bound result storage to 2 MiB of i32 limbs. A later trim may
            // briefly hold both this array and its compact copy (at most
            // another 2 MiB). Inputs that fit wider domains returned above.
            let limb_count: i32 = ((bits + 23) / 24) as i32;
            let remainder: i32 = (bits % 24) as i32;
            let mut top_mask: i32 = 16777215;
            let mut sign_mask: i32 = 8388608;
            if remainder != 0 {
                top_mask = (1 << remainder) - 1;
                sign_mask = 1 << (remainder - 1);
            }
            let source_digits: I32Array = value.digits;
            let source_length: i32 = len!(source_digits);
            let result_digits: I32Array = [0; limb_count];
            let mut carry: i32 = 1;
            let mut i: i32 = 0;
            while i < limb_count {
                let mut digit: i32 = 0;
                if i < source_length { digit = source_digits[i]; }
                if value.negative != 0 {
                    let complemented: i32 = 16777215 - digit + carry;
                    result_digits[i] = complemented & 16777215;
                    carry = complemented >> 24;
                } else {
                    result_digits[i] = digit;
                }
                i += 1;
            }
            result_digits[limb_count - 1] = result_digits[limb_count - 1] & top_mask;

            let mut negative: i32 = 0;
            if is_signed != 0 && (result_digits[limb_count - 1] & sign_mask) != 0 {
                negative = 1;
                carry = 1;
                i = 0;
                while i < limb_count {
                    let complemented: i32 = 16777215 - result_digits[i] + carry;
                    result_digits[i] = complemented & 16777215;
                    carry = complemented >> 24;
                    i += 1;
                }
                result_digits[limb_count - 1] = result_digits[limb_count - 1] & top_mask;
            }
            let mut used: i32 = limb_count;
            while used > 0 { if result_digits[used - 1] != 0 { break; } used -= 1; }
            if used == 0 { return fs_zero_bigint; }
            let mut digits: I32Array = result_digits;
            if used != limb_count {
                digits = [0; used];
                array_copy(I32Array, I32Array, digits, 0, result_digits, 0, used);
            }
            return BigInt { negative: negative, digits: digits };
        }

        fn fs_bigint_n_bits(value: anyref) -> i64 {
            let integer: Number = ToIntegerOrInfinity(value);
            // Valid ToIndex values are strictly below 2^53.
            if integer.value < 0.0 || integer.value >= 9007199254740992.0 || is_infinity(integer) {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid BigInt bit count")));
            }
            return integer.value as i64;
        }

        fn BigInt_asIntN(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let bits: i64 = fs_bigint_n_bits(first_argument_or_null(arguments));
            let value: BigInt = fs_to_bigint_abstract(second_argument_or_null(arguments));
            return fs_bigint_as_n(value, bits, 1);
        }

        fn BigInt_asUintN(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let bits: i64 = fs_bigint_n_bits(first_argument_or_null(arguments));
            let value: BigInt = fs_to_bigint_abstract(second_argument_or_null(arguments));
            return fs_bigint_as_n(value, bits, 0);
        }

        fn bigint_from_digits(digits: I32Array, base_from: i32, negative: i32) -> BigInt {
            let bigint_digits: I32Array = digits_to_bigint_array(digits, base_from);
            if len!(bigint_digits) == 0 { negative = 0; }
            return BigInt {
                negative: negative,
                digits: bigint_digits,
            };
        }

        // This is a simplified version of an algorithm that V8 uses
        fn digits_to_bigint_array(digits: I32Array, base_from: i32) -> I32Array {
            let bigint: I32Array = [0; len!(digits)];
            let bigint_length: i32 = 0;
            // it looks like if we use anything bigger than 2^24 we won't fit in the available
            // types and overflow. I could use i64 for calculations before filling in I32Array,
            // but I alo would like to leave some buffer for computation for addition,
            // multiplication etc.
            let BASE: i32 = 0x1000000; // 2^24
            let mut carry: i32;
            let mut i: i32;
            let mut temp: i32;
            let mut add_carry: i32;
            let mut total: i32;
            let result: I32Array;
            let mut d: i32;
            let mut di: i32 = 0;
            let digits_length: i32 = len!(digits);

            while di < digits_length {
                d = digits[di];
                carry = 0;
                i = 0;
                while i < bigint_length {
                    temp = bigint[i] * base_from + carry;
                    bigint[i] = temp % BASE;
                    carry = temp/BASE;
                    i += 1;
                }
                if carry > 0 {
                    bigint[bigint_length] = carry;
                    bigint_length += 1;
                }

                add_carry = d;
                i = 0;
                while add_carry > 0 && i < bigint_length {
                    total = bigint[i] + add_carry;
                    bigint[i] = total % BASE;
                    add_carry = total / BASE;
                    i += 1;
                }
                if add_carry > 0 {
                    bigint[bigint_length] = add_carry;
                    bigint_length += 1;
                }

                di += 1;
            }

            result = [0; bigint_length];

            i = 0;
            while i < bigint_length {
                result[i] = bigint[i];
                i += 1;
            }

            return result;
        }

        // Convert the unsigned base-2^24 limbs exactly, rounding only once.
        fn fs_bigint_number(bigint: BigInt) -> Number {
            let digits: I32Array = bigint.digits;
            let i: i32 = len!(digits) - 1;
            let bit: i32;
            let digit: i32;
            let kept: i32 = 0;
            let last: i32 = 0;
            let guard: i32 = 0;
            let guard_seen: i32 = 0;
            let sticky: i32 = 0;
            let significand: f64 = 0.0;
            let scale: f64 = 1.0;
            while i >= 0 {
                bit = 23;
                while bit >= 0 {
                    digit = (digits[i] >> bit) & 1;
                    if (kept != 0) || (digit != 0) {
                        if kept < 53 {
                            significand = significand * (2 as f64) + (digit as f64);
                            kept += 1;
                            last = digit;
                        } else {
                            scale = scale * (2 as f64);
                            if guard_seen == 0 { guard = digit; guard_seen = 1; }
                            else { sticky = sticky | digit; }
                        }
                    }
                    bit -= 1;
                }
                i -= 1;
            }
            if (guard != 0) && ((sticky != 0) || (last != 0)) {
                significand = significand + (1 as f64);
            }
            significand = significand * scale;
            if bigint.negative != 0 { significand = -significand; }
            return new_number(significand);
        }

        fn fs_radix_digit(c: i32) -> i32 {
            if (c >= 48) && (c <= 57) { return c - 48; }
            if (c >= 65) && (c <= 90) { return c - 55; }
            if (c >= 97) && (c <= 122) { return c - 87; }
            return 36;
        }

        fn fs_annex_b_escape_safe(code: i32) -> i32 {
            return ((code >= 48) && (code <= 57)) || ((code >= 65) && (code <= 90)) ||
                ((code >= 97) && (code <= 122)) || code == 64 || code == 42 || code == 43 ||
                code == 45 || code == 46 || code == 47 || code == 95;
        }

        fn fs_annex_b_hex_digit(code: i32) -> i32 {
            if (code >= 48) && (code <= 57) { return code - 48; }
            if (code >= 65) && (code <= 70) { return code - 65 + 10; }
            if (code >= 97) && (code <= 102) { return code - 97 + 10; }
            return -1;
        }

        // Return zero for no escape. Otherwise pack the consumed code-unit
        // count (including `%`) in the high 16 bits and the decoded unit low.
        fn fs_annex_b_unescape_match(data: I32Array, length: i32, index: i32) -> i32 {
            if data[index] != 37 { return 0; }
            if length - index > 5 {
                if data[index + 1] == 117 {
                    let code: i32 = 0;
                    let digit: i32;
                    let i: i32 = 0;
                    while i < 4 {
                        digit = fs_annex_b_hex_digit(data[index + 2 + i]);
                        if digit < 0 { return 0; }
                        code = code * 16 + digit;
                        i += 1;
                    }
                    return (5 << 16) | code;
                }
            }
            if length - index > 2 {
                let high: i32 = fs_annex_b_hex_digit(data[index + 1]);
                let low: i32 = fs_annex_b_hex_digit(data[index + 2]);
                if high >= 0 && low >= 0 { return (2 << 16) | (high * 16 + low); }
            }
            return 0;
        }

        fn Global_escape(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let string: String = ToString(first_argument_or_null(arguments));
            let data: I32Array = string.data;
            let length: i32 = string.length;
            let output_length: i32 = 0;
            let changed: i32 = 0;
            let i: i32 = 0;
            while i < length {
                let code: i32 = data[i];
                let width: i32 = 1;
                if !fs_annex_b_escape_safe(code) {
                    changed = 1;
                    if code < 256 { width = 3; } else { width = 6; }
                }
                if output_length > 2147483647 - width { fs_generated_string_limit(); }
                output_length += width;
                i += 1;
            }
            if changed == 0 { return string; }
            let output: I32Array = [0; output_length];
            let offset: i32 = 0;
            i = 0;
            while i < length {
                let code: i32 = data[i];
                if fs_annex_b_escape_safe(code) {
                    output[offset] = code;
                    offset += 1;
                } else if code < 256 {
                    output[offset] = 37;
                    output[offset + 1] = 48 + ((code >> 4) & 15);
                    if ((code >> 4) & 15) >= 10 { output[offset + 1] = 55 + ((code >> 4) & 15); }
                    output[offset + 2] = 48 + (code & 15);
                    if (code & 15) >= 10 { output[offset + 2] = 55 + (code & 15); }
                    offset += 3;
                } else {
                    output[offset] = 37;
                    output[offset + 1] = 117;
                    output[offset + 2] = 48 + ((code >> 12) & 15);
                    if ((code >> 12) & 15) >= 10 { output[offset + 2] = 55 + ((code >> 12) & 15); }
                    output[offset + 3] = 48 + ((code >> 8) & 15);
                    if ((code >> 8) & 15) >= 10 { output[offset + 3] = 55 + ((code >> 8) & 15); }
                    output[offset + 4] = 48 + ((code >> 4) & 15);
                    if ((code >> 4) & 15) >= 10 { output[offset + 4] = 55 + ((code >> 4) & 15); }
                    output[offset + 5] = 48 + (code & 15);
                    if (code & 15) >= 10 { output[offset + 5] = 55 + (code & 15); }
                    offset += 6;
                }
                i += 1;
            }
            return create_string_from_array(output);
        }

        fn Global_unescape(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let string: String = ToString(first_argument_or_null(arguments));
            let data: I32Array = string.data;
            let length: i32 = string.length;
            let output_length: i32 = length;
            let changed: i32 = 0;
            let i: i32 = 0;
            while i < length {
                let matched: i32 = fs_annex_b_unescape_match(data, length, i);
                if matched != 0 {
                    changed = 1;
                    output_length -= (matched >> 16);
                    i += (matched >> 16) + 1;
                } else {
                    i += 1;
                }
            }
            if changed == 0 { return string; }
            let output: I32Array = [0; output_length];
            let offset: i32 = 0;
            i = 0;
            while i < length {
                let matched: i32 = fs_annex_b_unescape_match(data, length, i);
                if matched != 0 {
                    output[offset] = matched & 65535;
                    offset += 1;
                    i += (matched >> 16) + 1;
                } else {
                    output[offset] = data[i];
                    offset += 1;
                    i += 1;
                }
            }
            return create_string_from_array(output);
        }

        fn Global_parseInt(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            // ToString precedes radix coercion, including observable hooks.
            let text: String = ToString(first_argument_or_null(arguments));
            let radix: i32 = ToInt32(second_argument_or_null(arguments));
            let data: I32Array = text.data;
            let length: i32 = text.length;
            let i: i32 = 0;
            let negative: i32 = 0;
            let start: i32;
            let count: i32;
            let digit: i32;
            let value: f64 = 0.0;
            let exact: i32 = 1;
            let digits: I32Array;
            let big: BigInt;
            if (radix != 0) && ((radix < 2) || (radix > 36)) {
                return new_number(f64::NAN);
            }
            // Tarnik's DSL && evaluates both sides; guard array accesses explicitly.
            while i < length {
                if !fs_is_whitespace(data[i]) { break; }
                i += 1;
            }
            if i < length {
                if data[i] == '-' { negative = 1; i += 1; }
                else if data[i] == '+' { i += 1; }
            }
            if (radix == 0) || (radix == 16) {
                if i + 1 < length {
                    if (data[i] == '0') && ((data[i + 1] == 'x') || (data[i + 1] == 'X')) {
                        radix = 16;
                        i += 2;
                    }
                }
            }
            if radix == 0 { radix = 10; }
            start = i;
            while i < length {
                digit = fs_radix_digit(data[i]);
                if digit >= radix { break; }
                value = value * (radix as f64) + (digit as f64);
                if value >= (9007199254740992.0 as f64) { exact = 0; }
                i += 1;
            }
            count = i - start;
            if count == 0 { return new_number(f64::NAN); }
            if exact != 0 {
                if negative != 0 { value = -value; }
                return new_number(value);
            }
            // Large integers use existing exact limbs, then round once to f64.
            // This avoids repeated floating-point rounding for long prefixes.
            digits = [0; count];
            i = 0;
            while i < count { digits[i] = fs_radix_digit(data[start + i]); i += 1; }
            big = bigint_from_digits(digits, radix, negative);
            return fs_bigint_number(big);
        }

        fn Global_parseFloat(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            // Find the longest decimal or Infinity prefix, then use the shared
            // string-to-number conversion.
            let text: String = ToString(first_argument_or_null(arguments));
            let data: I32Array = text.data;
            let length: i32 = text.length;
            let start: i32 = 0;
            let end: i32;
            let i: i32;
            let digits: i32 = 0;
            let exponent_digits: i32 = 0;
            let negative: i32 = 0;
            let candidate: String;
            if length == 0 { return new_number(f64::NAN); }
            while start < length {
                if !fs_is_whitespace(data[start]) { break; }
                start += 1;
            }
            i = start;
            if i < length {
                if data[i] == '+' { i += 1; }
                else if data[i] == '-' { negative = 1; i += 1; }
            }
            if length - i >= 8 {
                if data[i] == 'I' && data[i+1] == 'n' && data[i+2] == 'f' && data[i+3] == 'i' && data[i+4] == 'n' && data[i+5] == 'i' && data[i+6] == 't' && data[i+7] == 'y' {
                    if negative != 0 { return new_number(f64::NEG_INFINITY); }
                    return new_number(f64::INFINITY);
                }
            }
            while i < length {
                if data[i] < '0' || data[i] > '9' { break; }
                digits += 1;
                i += 1;
            }
            if i < length {
                if data[i] == '.' {
                    i += 1;
                    while i < length {
                        if data[i] < '0' || data[i] > '9' { break; }
                        digits += 1;
                        i += 1;
                    }
                }
            }
            if digits == 0 { return new_number(f64::NAN); }
            end = i;
            if i < length {
                if data[i] == 'e' || data[i] == 'E' {
                    i += 1;
                    if i < length {
                        if data[i] == '+' || data[i] == '-' { i += 1; }
                    }
                    while i < length {
                        if data[i] < '0' || data[i] > '9' { break; }
                        exponent_digits += 1;
                        i += 1;
                    }
                    if exponent_digits > 0 { end = i; }
                }
            }
            candidate = text;
            if start != 0 || end != length { candidate = fs_parse_float_slice(text, start, end); }
            return ToNumber(candidate);
        }

        fn fs_parse_float_slice(text: String, start: i32, end: i32) -> String {
            let data: I32Array = text.data;
            let output: I32Array = [0; end - start];
            array_copy(I32Array, I32Array, output, 0, data, start, end - start);
            return String { data: output, length: end - start };
        }

        fn reverse_i32_array(array: I32Array) -> I32Array {
            let len: i32 = len!(array);
            let reversed: I32Array = [0; len];
            let mut i: i32 = 0;
            let mut j: i32 = len - 1;
            while i < len {
                reversed[i] = array[j];

                i += 1;
                j -= 1;
            }

            return reversed;
        }

        fn remove_trailing_zeroes_i32_array(array: I32Array) -> I32Array {
            let len: i32 = len!(array);
            let mut i: i32 = len - 1;
            let mut j: i32 = 0;
            let result: I32Array;

            while array[i] == 0 {
                i -= 1;
                if i < 0 {
                    break;
                }
            }

            if i < len - 1 {
                // at least one trailing zero
                result = [0; i + 1];
                while j < i + 1 {
                    result[j] = array[j];
                    j += 1;
                }
                return result;
            }

            return array;
        }

        fn expand_i32_array(array: I32Array, new_capacity: i32) -> I32Array {
            let result: I32Array = [0; new_capacity];
            let len: i32 = len!(array);
            let i: i32 = 0;
            while i < len {
                result[i] = array[i];
                i += 1;
            }

            return result;
        }

        fn BigIntToString(bigint: BigInt, base: i32) -> String {
            let limbs: I32Array = bigint.digits;
            if len!(limbs) == 0 { return create_string_from_array("0"); }
            if len!(limbs) == 1 && limbs[0] == 0 { return create_string_from_array("0"); }
            let digits: I32Array = from_bigint_to_digits(limbs, base);
            let len: i32 = len!(digits);
            let chars: I32Array = [0; len];
            let mut i: i32 = 0;

            while i < len {
                let digit: i32 = digits[i];
                chars[i] = digit + 48;
                if digit >= 10 { chars[i] = digit + 87; }
                i += 1;
            }

            let result: String = String {
                data: chars,
                length: len
            };

            if bigint.negative {
                result = add_strings(create_string_from_array("-"), result);
            }

            return result;
        }

        fn from_bigint_to_digits(bigint: I32Array, base: i32) -> I32Array {
            // BigInts are immutable: copy limbs once, then divide the working
            // copy in place. Its active length shrinks without allocating a
            // quotient, reversal, and trim array for every output digit.
            let length: i32 = len!(bigint);
            let quotient: I32Array = [0; length];
            array_copy(I32Array, I32Array, quotient, 0, bigint, 0, length);
            let digits: I32Array = [0; length];
            let active: i32 = length;
            let count: i32 = 0;
            while active > 0 {
                let carry: i32 = 0;
                let i: i32 = active;
                while i > 0 {
                    i -= 1;
                    let current: i32 = quotient[i] + carry * 0x1000000;
                    quotient[i] = current / base;
                    carry = current % base;
                }
                while active > 0 {
                    if quotient[active - 1] != 0 { break; }
                    active -= 1;
                }
                if count == len!(digits) { digits = expand_i32_array(digits, len!(digits) * 2); }
                digits[count] = carry;
                count += 1;
            }
            let result: I32Array = [0; count];
            let i: i32 = 0;
            while i < count { result[i] = digits[count - i - 1]; i += 1; }
            return result;
        }

        fn number_to_string_memory(value: f64, radix: i32, offset: i32) -> i32 {
            let mut current_offset: i32 = offset;

            // Handle NaN
            if value != value {
                memory::<i8>[current_offset] = 'N';
                memory::<i8>[current_offset + 1] = 'a';
                memory::<i8>[current_offset + 2] = 'N';
                return 3;
            }

            // Handle Infinity
            if value == f64::INFINITY {
                memory::<i8>[current_offset] = 'I';
                memory::<i8>[current_offset + 1] = 'n';
                memory::<i8>[current_offset + 2] = 'f';
                memory::<i8>[current_offset + 3] = 'i';
                memory::<i8>[current_offset + 4] = 'n';
                memory::<i8>[current_offset + 5] = 'i';
                memory::<i8>[current_offset + 6] = 't';
                memory::<i8>[current_offset + 7] = 'y';
                return 8;
            } else if value == f64::NEG_INFINITY {
                memory::<i8>[current_offset] = '-';
                current_offset += 1;
                memory::<i8>[current_offset] = 'I';
                memory::<i8>[current_offset + 1] = 'n';
                memory::<i8>[current_offset + 2] = 'f';
                memory::<i8>[current_offset + 3] = 'i';
                memory::<i8>[current_offset + 4] = 'n';
                memory::<i8>[current_offset + 5] = 'i';
                memory::<i8>[current_offset + 6] = 't';
                memory::<i8>[current_offset + 7] = 'y';
                return 9;
            }

            if value == 0.0 || value == -0.0 {
                memory::<i8>[current_offset] = '0';
                return 1;
            }

            // Validate radix
            if radix < 2 || radix > 36 {
                // TODO: throw RangeError
                return 0;
            }

            // Use specal function for 10 base, that support scientific notation
            if radix == 10 {
                return writeF64AsAscii(value, offset);
            }

            // Determine sign and absolute value
            let is_negative: i32;
            if value < 0.0 {
                is_negative = 1;
            } else {
                is_negative = 0;
            }
            let mut abs_value: f64;
            if is_negative != 0 {
                abs_value = -value;
            } else {
                abs_value = value;
            }

            // Split into integer and fractional parts
            let integer_part: f64 = trunc!(abs_value);
            let fractional_part: f64 = abs_value - integer_part;
            let mut digit: i32;
            let mut divisor: f64;
            let mut divided: f64;
            let mut truncated: f64;
            let mut remainder: f64;

            // Convert integer part to digits in reverse order
            let mut int_digits: I32Array = [0; 64];
            let mut int_count: i32 = 0;
            let mut int_val: f64 = integer_part;

            if int_val == 0.0 {
                int_digits[0] = 0;
                int_count = 1;
            } else {
                while int_val > 0.0 && int_count < 64 {
                    divisor = radix as f64;
                    divided = int_val / divisor;
                    truncated = trunc!(divided);
                    remainder = int_val - truncated * divisor;
                    digit = remainder as i32;
                    int_digits[int_count] = digit;
                    int_count += 1;
                    int_val = truncated;
                }
            }

            // Convert fractional part to digits
            let mut frac_digits: I32Array = [0; 20];
            let mut frac_count: i32 = 0;
            let mut frac_val: f64 = fractional_part;

            while frac_val > 0.0 && frac_count < 20 {
                frac_val = frac_val * radix as f64;
                digit = trunc!(frac_val) as i32;
                frac_digits[frac_count] = digit;
                frac_count += 1;
                frac_val -= digit as f64;
            }

            // Write sign if negative
            if is_negative != 0 {
                memory::<i8>[current_offset] = '-';
                current_offset += 1;
            }

            let mut c: i32;

            // Write integer part in reverse order
            let mut i: i32 = int_count - 1;
            while i >= 0 {
                digit = int_digits[i];
                if digit < 10 {
                    c = '0' + digit;
                } else {
                    c = 'a' + (digit - 10);
                }
                memory::<i8>[current_offset] = c;
                current_offset += 1;
                i -= 1;
            }

            // Write fractional part if any
            if frac_count > 0 {
                memory::<i8>[current_offset] = '.';
                current_offset += 1;

                i = 0;
                while i < frac_count {
                    digit = frac_digits[i];
                    if digit < 10 {
                        c = '0'+ digit;
                    } else {
                        c = 'a' + (digit - 10);
                    }
                    memory::<i8>[current_offset] = c;
                    current_offset += 1;
                    i += 1;
                }

                // Trim trailing zeros
                while current_offset > offset && memory::<i8>[current_offset - 1] == '0' {
                    current_offset -= 1;
                }

                // Remove decimal point if no fractional digits left
                if current_offset > offset && memory::<i8>[current_offset - 1] == '.' {
                    current_offset -= 1;
                }
            }

            return current_offset - offset;
        }

        fn Object_create_simple(value: anyref) -> anyref {
            return Object_create(global_scope as Scope, null, create_arguments_1(value), null);
        }

        fn Object_create(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let object: Object = create_object();

            if len!(arguments) == 0 {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Object.create: At least 1 argument required, but only 0 passed")));
            }

            let prototype: anyref = arguments[0];

            if !is_null(prototype) && !is_object(prototype) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Object.create: first argument has to be either null or an object")));
            }

            object.own_prototype = prototype;

            let properties: anyref = second_argument_or_null(arguments);

            Object_defineProperties(scope, null, create_arguments_2(object, properties), null);

            return object;
        }

        fn Object_keys(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let strings: StringArray = get_own_enumerable_property_names(ToObject(first_argument_or_null(arguments)));
            let result: Array = create_array(len!(strings));
            let result_array: AnyrefArray = result.array;
            let length: i32 = len!(strings);
            let mut i: i32 = 0;
            while i < length {
                result_array[i] = strings[i];
                i+=1;
            }

            return result;
        }

        fn Object_values(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_object_values_or_entries(ToObject(first_argument_or_null(arguments)), 0);
        }

        fn Object_entries(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_object_values_or_entries(ToObject(first_argument_or_null(arguments)), 1);
        }

        fn fs_object_values_or_entries(target: anyref, entries: i32) -> anyref {
            // Keep every own string key in the snapshot, including currently
            // non-enumerable keys: an earlier getter may make one enumerable.
            let keys: StringArray = get_own_property_names(target);
            let result: Array = create_array(len!(keys));
            let result_data: AnyrefArray = result.array;
            let count: i32 = 0;
            let i: i32 = 0;
            while i < len!(keys) {
                let key: String = keys[i] as String;
                // A prior getter may have deleted a key or changed its current
                // enumerability. Recheck immediately before performing Get.
                if fs_is_own_enumerable_string(target, key) {
                    let value: anyref = get_property_or_array_value(target, key);
                    if entries {
                        let pair: Array = create_array(2);
                        let pair_data: AnyrefArray = pair.array;
                        pair_data[0] = key;
                        pair_data[1] = value;
                        result_data[count] = pair;
                    } else {
                        result_data[count] = value;
                    }
                    count += 1;
                }
                i += 1;
            }
            array_set_length(result, count);
            return result;
        }

        fn Object_fromEntries(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let result: Object = create_object();
            let iterable: anyref = first_argument_or_null(arguments);
            let iterator: anyref = get_iterator(iterable);
            let next_method: anyref = get_iterator_next_method(iterator);

            while 1 {
                // Errors while advancing the iterator (including Get(next),
                // calling next, and reading done/value) propagate directly.
                // IteratorClose applies only after a value has been yielded,
                // while processing that entry.
                let step: anyref = get_iterator_next(iterator, next_method);
                if is_iterator_done(step) { return result; }
                let entry: anyref = get_iterator_result_value(step);

                try {
                    if !is_object(entry) {
                        throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator value is not an entry object")));
                    }
                    let entry_object: anyref = entry;
                    let key: anyref = fs_get_numeric_index(entry_object, 0.0);
                    let value: anyref = fs_get_numeric_index(entry_object, 1.0);
                    let property_key: anyref = ToPropertyKey(key);
                    // CreateDataProperty semantics: defining an own data
                    // property avoids inherited setters, including __proto__.
                    fs_define_literal_property(result, property_key, value);
                } catch(JSException, exception: anyref) {
                    fs_iterator_close(iterator, 1);
                    throw!(JSException, exception);
                }
            }
            return result;
        }

        fn Object_groupBy(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let items: anyref = first_argument_or_null(arguments);
            let callback: anyref = second_argument_or_null(arguments);
            if is_null_or_undefined(items) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Object.groupBy items must not be null or undefined")));
            }
            if !ref_test!(callback, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Object.groupBy callback must be callable")));
            }
            let iterator: anyref = get_iterator(items);
            let next_method: anyref = get_iterator_next_method(iterator);
            let groups: Object = create_object();
            groups.own_prototype = null;
            let index: i64 = 0;
            let max_exact_integer: i64 = 9007199254740991;

            while 1 {
                if index >= max_exact_integer {
                    try {
                        throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Object.groupBy index exceeds the safe integer limit")));
                    } catch(JSException, exception: anyref) {
                        fs_iterator_close(iterator, 1);
                        throw!(JSException, exception);
                    }
                }
                let step: anyref = get_iterator_next(iterator, next_method);
                if is_iterator_done(step) { return groups; }
                let value: anyref = get_iterator_result_value(step);

                try {
                    let key_value: anyref = fs_call_explicit(callback as Function, null, create_arguments_2(value, new_number(index as f64)), null);
                    let key: anyref = ToPropertyKey(key_value);
                    let existing: Nullable<Property> = null;
                    if ref_test!(key, Symbol) {
                        existing = get_own_property_sym(groups, key as Symbol);
                    } else {
                        existing = get_own_property_str(groups, key);
                    }
                    let group: Array;
                    if ref_test!(existing, null) {
                        group = create_array(0);
                        array_set_length(group, 1);
                        let elements: AnyrefArray = group.array;
                        elements[0] = value;
                        fs_define_literal_property(groups, key, group);
                    } else {
                        let property: Property = existing as Property;
                        group = property.value as Array;
                        let length: i32 = group.length;
                        if length == 2147483647 { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid array length"))); }
                        array_set_length(group, length + 1);
                        let elements: AnyrefArray = group.array;
                        elements[length] = value;
                    }
                } catch(JSException, exception: anyref) {
                    fs_iterator_close(iterator, 1);
                    throw!(JSException, exception);
                }
                index += 1;
            }
            return groups;
        }

        fn fs_descriptor_object(value: anyref, flags: i32) -> Object {
            let result: Object = create_object();
            if ref_test!(value, AccessorMethod) {
                fs_define_literal_named(result, data!("get"), (value as AccessorMethod).get);
                fs_define_literal_named(result, data!("set"), (value as AccessorMethod).set);
            } else {
                fs_define_literal_named(result, data!("value"), value);
                fs_define_literal_named(result, data!("writable"), new_boolean((flags & PROPERTY_WRITABLE) != 0));
            }
            fs_define_literal_named(result, data!("enumerable"), new_boolean((flags & PROPERTY_ENUMERABLE) != 0));
            fs_define_literal_named(result, data!("configurable"), new_boolean((flags & PROPERTY_CONFIGURABLE) != 0));
            return result;
        }

        fn fs_get_own_property_descriptor(obj: anyref, key: anyref) -> anyref {
            if ref_test!(key, String) {
                let text: String = key as String;
                let string: anyref = obj;
                if ref_test!(obj, Object) {
                    let inner: anyref = (obj as Object).value;
                    if ref_test!(inner, String) || ref_test!(inner, StaticString) { string = inner; }
                }
                if ref_test!(string, String) || ref_test!(string, StaticString) {
                    let length: i32 = fs_regex_string_length(string);
                    if get_data_offset_str(text.data) == data!("length") {
                        return fs_descriptor_object(new_number(length as f64), 0);
                    }
                    let index: i64 = fs_array_index_key(text);
                    if index >= (0 as i64) && index < (length as i64) {
                        let characters: I32Array = [0; 1];
                        characters[0] = fs_regex_string_code(string, index as i32);
                        return fs_descriptor_object(String { data: characters, length: 1 }, PROPERTY_ENUMERABLE);
                    }
                }
            }
            // Array length is an internal own data property rather than a
            // PropertyMap entry. Reflect its live attributes directly, so
            // Object.getOwnPropertyDescriptors does not materialize an
            // intermediate Property for this key.
            if ref_test!(obj, Array) && ref_test!(key, String) {
                let text: String = key as String;
                if get_data_offset_str(text.data) == data!("length") {
                    let array: Array = obj as Array;
                    let flags: i32 = 0;
                    if array.length_writable & 1 != 0 { flags = PROPERTY_WRITABLE; }
                    return fs_descriptor_object(new_number(array.length as f64), flags);
                }
            }
            // Integer-indexed exotic descriptors are synthesized from the
            // current view contents. Check canonical numeric names before
            // ordinary property lookup; invalid canonical indices are absent
            // and cannot fall through to an ordinary named property.
            if fs_is_uint8array(obj) && ref_test!(key, String) {
                let index: i64 = fs_uint8array_index_key(key as String);
                if index != (-1 as i64) {
                    let view: Uint8ArrayRecord = fs_uint8array_record(obj);
                    if !fs_uint8array_valid_index(view, index) { return null; }
                    return fs_descriptor_object(fs_uint8array_get_index(view, index as f64), PROPERTY_WRITABLE | PROPERTY_ENUMERABLE | PROPERTY_CONFIGURABLE);
                }
            }
            let property: Nullable<Property> = null;
            if ref_test!(key, Symbol) { property = get_own_property_sym(obj, key as Symbol); }
            else { property = get_own_property_str(obj, key); }
            if !ref_test!(property, null) {
                let descriptor: Property = property as Property;
                return fs_descriptor_object(descriptor.value, descriptor.flags);
            }
            if ref_test!(obj, Array) && ref_test!(key, String) {
                let index: i64 = fs_array_index_key(key as String);
                if index >= (0 as i64) && index < (2147483647 as i64) {
                    let array: Array = obj as Array;
                    if is_array_element_available(array, index as i32) {
                        let values: AnyrefArray = array.array;
                        return fs_descriptor_object(values[index as i32], PROPERTY_WRITABLE | PROPERTY_ENUMERABLE | PROPERTY_CONFIGURABLE);
                    }
                }
            }
            return null;
        }

        fn Object_getOwnPropertyDescriptor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let obj: anyref = ToObject(first_argument_or_null(arguments));
            let key: anyref = ToPropertyKey(second_argument_or_null(arguments));
            return fs_get_own_property_descriptor(obj, key);
        }

        fn Object_getOwnPropertyDescriptors(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = ToObject(first_argument_or_null(arguments));
            let result: Object = create_object();

            // Own string keys precede own symbol keys in [[OwnPropertyKeys]].
            // Snapshot both lists before creating output properties, then ask
            // the descriptor operation for each current own descriptor. This
            // inspects accessor records without invoking their getters.
            let names: StringArray = get_own_property_names(target);
            let index: i32 = 0;
            while index < len!(names) {
                let string_key: String = names[index] as String;
                let descriptor: anyref = fs_get_own_property_descriptor(target, string_key);
                if !ref_test!(descriptor, null) {
                    fs_define_literal_property(result, string_key, descriptor);
                }
                index += 1;
            }

            // Symbol entries are kept densely in the target's cold interner;
            // walk them directly instead of allocating a guest Array and its
            // argument list just to enumerate the keys. Descriptor creation
            // and result writes do not mutate the target interner, so the
            // captured entry count remains a stable snapshot.
            let properties: Nullable<PropertyMap> = fs_existing_propertymap(target);
            if !ref_test!(properties, null) {
                let map: PropertyMap = properties as PropertyMap;
                if !ref_test!(map.interner, null) {
                    let interner: Interner = map.interner as Interner;
                    let symbol_entries: SymPropertyEntriesArray = interner.sym_entries;
                    let symbol_count: i32 = interner.sym_size;
                    index = 0;
                    while index < symbol_count {
                        let entry: SymPropertyMapEntry = symbol_entries[index] as SymPropertyMapEntry;
                        let symbol_key: Symbol = entry.key;
                        let descriptor: anyref = fs_get_own_property_descriptor(target, symbol_key);
                        if !ref_test!(descriptor, null) {
                            fs_define_literal_property(result, symbol_key, descriptor);
                        }
                        index += 1;
                    }
                }
            }
            return result;
        }

        fn Object_getOwnPropertyNames(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            // Unlike Object.keys, this includes non-enumerable own string keys.
            let target: anyref = ToObject(first_argument_or_null(arguments));
            let strings: StringArray = get_own_property_names(target);
            let result: Array = create_array(len!(strings));
            let result_array: AnyrefArray = result.array;
            let length: i32 = len!(strings);
            let mut i: i32 = 0;
            while i < length {
                result_array[i] = strings[i];
                i+=1;
            }

            return result;
        }

        fn Object_getOwnPropertySymbols(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = ToObject(first_argument_or_null(arguments));
            // Symbol enumeration only needs an already-created own-property
            // map. In particular, inspecting a function's symbols must not
            // materialize its lazy name/length/prototype properties.
            // Arguments objects are the exception: their own @@iterator is
            // specified at creation, while their compact indexed properties
            // stay virtual until reflection first needs an ordinary map.
            let properties: Nullable<PropertyMap> = null;
            if ref_test!(target, ArgumentsObject) {
                properties = fs_arguments_properties(target as ArgumentsObject);
            } else {
                properties = fs_existing_propertymap(target);
            }
            if ref_test!(properties, null) { return create_array(0); }
            let map: PropertyMap = properties as PropertyMap;
            if ref_test!(map.interner, null) { return create_array(0); }
            let interner: Interner = map.interner as Interner;
            let entries: SymPropertyEntriesArray = interner.sym_entries;
            let size: i32 = interner.sym_size;
            let result: Array = create_array(size);
            let result_entries: AnyrefArray = result.array;
            let index: i32 = 0;
            while index < size {
                let entry: SymPropertyMapEntry = entries[index] as SymPropertyMapEntry;
                result_entries[index] = entry.key;
                index += 1;
            }
            return result;
        }

        fn Object_propertyIsEnumerable(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let key: anyref = ToPropertyKey(first_argument_or_null(arguments));
            let target: anyref = ToObject(this);
            let property: Nullable<Property>;
            if ref_test!(key, Symbol) { property = get_own_property_sym(target, key as Symbol); }
            else { property = get_own_property_str(target, key); }
            if ref_test!(property, null) { return new_boolean(0); }
            return new_boolean(((property as Property).flags & PROPERTY_ENUMERABLE) != 0);
        }

        fn fs_has_ordinary_object_key(object: Object, text: String) -> i32 {
            let map: PropertyMap = object.properties;
            let offset: i32 = get_data_offset_str(text.data);
            if !ref_test!(map.shape, null) { return fs_compact_slot(map, offset) >= 0; }
            if offset == 0 { current_string_lookup = text; }
            return !ref_test!(propertymap_get(map, offset), null);
        }

        // The key is already converted. Check exotic own properties without
        // allocating descriptors or walking the prototype chain.
        fn fs_has_own_key(value: anyref, key: anyref) -> i32 {
            let property: Nullable<Property>;
            if ref_test!(key, Symbol) {
                property = get_own_property_sym(value, key as Symbol);
            } else {
                let text: String = key as String;
                let index: i64 = -1 as i64;
                let string: anyref = value;
                if ref_test!(value, Object) {
                    let inner: anyref = (value as Object).value;
                    if fs_is_uint8array(value) {
                        let typed_index: i64 = fs_uint8array_index_key(text);
                        if typed_index != (-1 as i64) { return fs_uint8array_valid_index(inner as Uint8ArrayRecord, typed_index); }
                    }
                    if ref_test!(inner, String) || ref_test!(inner, StaticString) { string = inner; }
                }
                let length: i32 = -1;
                if ref_test!(string, String) { length = (string as String).length; }
                else if ref_test!(string, StaticString) { length = (string as StaticString).length; }
                if length >= 0 || ref_test!(value, Array) { index = fs_array_index_key(text); }
                if length >= 0 {
                    if get_data_offset_str(text.data) == data!("length") { return 1; }
                    if index >= (0 as i64) && index < (length as i64) { return 1; }
                }
                if ref_test!(value, Array) {
                    if get_data_offset_str(text.data) == data!("length") { return 1; }
                    if index >= (0 as i64) && index < (2147483647 as i64) {
                        if is_array_element_available(value as Array, index as i32) { return 1; }
                    }
                }
                if ref_test!(value, Object) {
                    return fs_has_ordinary_object_key(value as Object, text);
                }
                property = get_own_property_str(value, text);
            }
            return !ref_test!(property, null);
        }

        // HasProperty uses the already-converted key and never calls getters.
        // Integer-indexed views stop prototype traversal for every canonical
        // numeric key, including invalid or out-of-bounds indices.
        fn fs_has_property_key(target: anyref, key: anyref) -> i32 {
            let current: anyref = target;
            while !ref_test!(current, null) {
                let ordinary_checked: i32 = 0;
                if ref_test!(key, String) && fs_is_uint8array(current) {
                    let index: i64 = fs_uint8array_index_key(key as String);
                    if index != (-1 as i64) { return fs_uint8array_valid_index(fs_uint8array_record(current), index); }
                    if fs_has_ordinary_object_key(current as Object, key as String) { return 1; }
                    ordinary_checked = 1;
                }
                if !ordinary_checked { if fs_has_own_key(current, key) { return 1; } }
                if ref_test!(current, Array) { current = (current as Array).own_prototype; }
                else { current = get_own_prototype(current); }
            }
            return 0;
        }

        fn Object_hasOwnProperty(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let key: anyref = ToPropertyKey(first_argument_or_null(arguments));
            let value: anyref = ToObject(this);
            return new_boolean(fs_has_own_key(value, key));
        }

        fn Object_hasOwn(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: anyref = first_argument_or_null(arguments);
            // ToObject has no observable effect for non-null primitives here:
            // their transient wrappers are never exposed to the property key.
            if is_null_or_undefined(value) { ToObject(value); }
            let key: anyref = ToPropertyKey(second_argument_or_null(arguments));
            return new_boolean(fs_has_own_key(value, key));
        }

        fn create_error(constructor_offset: i32, message: String) -> Object {
            let intrinsic: Nullable<Function> = null;
            let prototype: Nullable<Object> = null;
            if constructor_offset == data!("ReferenceError") { intrinsic = fs_reference_error_constructor; prototype = fs_reference_error_prototype; }
            else if constructor_offset == data!("TypeError") { intrinsic = fs_type_error_constructor; prototype = fs_type_error_prototype; }
            else if constructor_offset == data!("RangeError") { intrinsic = fs_range_error_constructor; prototype = fs_range_error_prototype; }
            else if constructor_offset == data!("SyntaxError") { intrinsic = fs_syntax_error_constructor; prototype = fs_syntax_error_prototype; }
            else if constructor_offset == data!("EvalError") { intrinsic = fs_eval_error_constructor; prototype = fs_eval_error_prototype; }
            else if constructor_offset == data!("URIError") { intrinsic = fs_uri_error_constructor; prototype = fs_uri_error_prototype; }
            if ref_test!(intrinsic, null) { intrinsic = get_variable(global_scope as Scope, constructor_offset) as Function; }
            let constructor: Function = intrinsic as Function;
            let new_instance: Object = create_object();
            new_instance.value = fs_error_data_marker as Object;
            call_function(constructor, new_instance, create_arguments_1(message), create_function_metadata(constructor));

            if ref_test!(prototype, null) { new_instance.own_prototype = get_property_value(constructor, data!("prototype")); }
            else { new_instance.own_prototype = prototype; }
            set_property_value(new_instance, data!("constructor"), constructor);

            return new_instance;
        }

        // Convert and snapshot ToPropertyDescriptor fields before any target
        // writes. The compact record preserves presence separately from value.
        fn fs_snapshot_property_descriptor(descriptor: anyref) -> FSSavedDescriptor {
            if is_primitive(descriptor) { fs_invalid_descriptor(); }
            let flags: i32 = 0;
            let value: anyref = null;
            let getter: anyref = null;
            let setter: anyref = null;
            let has_enumerable: i32 = fs_has_named_property(descriptor, data!("enumerable"));
            if has_enumerable {
                flags = flags | 1;
                if is_true(ToBoolean(get_property_value(descriptor, data!("enumerable")))) { flags = flags | 2; }
            }
            let has_configurable: i32 = fs_has_named_property(descriptor, data!("configurable"));
            if has_configurable {
                flags = flags | 4;
                if is_true(ToBoolean(get_property_value(descriptor, data!("configurable")))) { flags = flags | 8; }
            }
            let has_value: i32 = fs_has_named_property(descriptor, data!("value"));
            if has_value { flags = flags | 16; value = get_property_value(descriptor, data!("value")); }
            let has_writable: i32 = fs_has_named_property(descriptor, data!("writable"));
            if has_writable {
                flags = flags | 32;
                if is_true(ToBoolean(get_property_value(descriptor, data!("writable")))) { flags = flags | 64; }
            }
            let has_get: i32 = fs_has_named_property(descriptor, data!("get"));
            if has_get {
                getter = get_property_value(descriptor, data!("get"));
                if !ref_test!(getter, null) && !ref_test!(getter, Function) { fs_invalid_descriptor(); }
                flags = flags | 128;
            }
            let has_set: i32 = fs_has_named_property(descriptor, data!("set"));
            if has_set {
                setter = get_property_value(descriptor, data!("set"));
                if !ref_test!(setter, null) && !ref_test!(setter, Function) { fs_invalid_descriptor(); }
                flags = flags | 256;
            }
            if (has_get || has_set) && (has_value || has_writable) { fs_invalid_descriptor(); }
            return FSSavedDescriptor { flags: flags, value: value, getter: getter, setter: setter };
        }

        fn Object_defineProperties(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let object: anyref = first_argument_or_null(arguments);
            let properties: anyref = second_argument_or_null(arguments);

            if is_primitive(object) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Object.defineProperties called on non-object")));
            }

            let property_map_maybe: Nullable<PropertyMap> = get_propertymap(properties);

            if ref_test!(property_map_maybe, null) {
                return object;
            }

            let property_map: PropertyMap = property_map_maybe as PropertyMap;
            fs_materialize_propertymap(property_map);
            let size: i32 = property_map.size;
            let mut i: i32 = 0;
            let entries: PropertyEntriesArray = property_map.entries;
            // A descriptor getter may grow, delete from, or redefine the
            // source map. Retain the initial keys, then check each current own
            // descriptor before Get. Do not keep stale slots across callbacks.
            let keys: I32Array = [0; size];
            while i < size {
                keys[i] = entries[i].key;
                i += 1;
            }
            let entry: Nullable<Property>;
            // Resolve map-local interned IDs before callbacks can mutate or
            // grow the source map and its interner.
            let property_names: AnyrefArray = [null; size];
            i = 0;
            while i < size {
                property_names[i] = get_property_name(property_map, keys[i]);
                i += 1;
            }

            // Descriptor getters and conversion can throw. Stage their
            // results before defining anything on the target.
            let descriptors: AnyrefArray = [null; size];
            i = 0;
            while i < size {
                entry = propertymap_get(property_map, keys[i]);
                if !ref_test!(entry, null) {
                    if (entry as Property).flags & PROPERTY_ENUMERABLE != 0 {
                        descriptors[i] = fs_snapshot_property_descriptor(get_value_of_property(entry, properties));
                    }
                }
                i += 1;
            }

            i = 0;
            while i < size {
                if !ref_test!(descriptors[i], null) {
                    let descriptor: FSSavedDescriptor = descriptors[i] as FSSavedDescriptor;
                    let flags: i32 = descriptor.flags;
                    if !fs_apply_property_descriptor(
                        object, property_names[i],
                        flags & 1 != 0, flags & 2 != 0,
                        flags & 4 != 0, flags & 8 != 0,
                        flags & 16 != 0, descriptor.value,
                        flags & 32 != 0, flags & 64 != 0,
                        flags & 128 != 0, descriptor.getter,
                        flags & 256 != 0, descriptor.setter) { fs_invalid_descriptor(); }
                }
                i += 1;
            }

            return object;
        }

        // SameValue differs from strict equality for NaN and signed zero.
        fn fs_same_value(left: anyref, right: anyref) -> i32 {
            if ref_test!(left, Number) && ref_test!(right, Number) {
                let a: f64 = (left as Number).value;
                let b: f64 = (right as Number).value;
                if a != a { return b != b; }
                if a == 0.0 && b == 0.0 { return (1.0 as f64 / a) == (1.0 as f64 / b); }
                return a == b;
            }
            return strict_equal(left, right) as i32;
        }

        // SameValueZero is used by TypedArray.prototype.includes: NaNs match
        // each other and the two zero signs are equivalent.
        fn fs_same_value_zero(left: anyref, right: anyref) -> i32 {
            if ref_test!(left, Number) && ref_test!(right, Number) {
                let a: f64 = (left as Number).value;
                let b: f64 = (right as Number).value;
                if a != a { return b != b; }
                return (a == b) as i32;
            }
            return strict_equal(left, right) as i32;
        }

        fn Object_is(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return new_boolean(fs_same_value(first_argument_or_null(arguments), second_argument_or_null(arguments)));
        }

        fn fs_invalid_descriptor() {
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid property descriptor")));
        }

        // Canonical array indices exclude leading zeroes and 2^32-1.
        fn fs_array_index_key(key: String) -> i64 {
            let length: i32 = key.length;
            let digits: I32Array = key.data;
            if length == 0 || length > 10 { return -1 as i64; }
            if length > 1 { if digits[0] == 48 { return -1 as i64; } }
            let result: i64 = 0;
            let i: i32 = 0;
            while i < length {
                let digit: i32 = digits[i] - 48;
                if digit < 0 || digit > 9 { return -1 as i64; }
                result = result * (10 as i64) + (digit as i64);
                if result > ((4294967296.0 as i64) - (2 as i64)) { return -1 as i64; }
                i += 1;
            }
            return result;
        }

        // String wrappers expose immutable own characters and length without
        // storing one descriptor for each code unit.
        fn fs_string_exotic_property(target: Object, key: String) -> Nullable<Property> {
            let string: anyref = target.value;
            if ref_test!(string, null) { return null; }
            if !ref_test!(string, String) && !ref_test!(string, StaticString) { return null; }
            let length: i32 = fs_regex_string_length(string);
            let digits: I32Array = key.data;
            if key.length == 6 {
                if digits[0] == 108 && digits[1] == 101 && digits[2] == 110 && digits[3] == 103 && digits[4] == 116 && digits[5] == 104 {
                    return Property { value: new_number(length as f64), flags: 0, key: 0 };
                }
            }
            let index: i64 = fs_array_index_key(key);
            if index >= (0 as i64) && index < (length as i64) {
                let characters: I32Array = [0; 1];
                characters[0] = fs_regex_string_code(string, index as i32);
                return Property { value: String { data: characters, length: 1 }, flags: PROPERTY_ENUMERABLE, key: 0 };
            }
            return null;
        }

        fn fs_string_exotic_named_property(target: Object, name: i32) -> Nullable<Property> {
            let inner: anyref = target.value;
            if ref_test!(inner, null) { return null; }
            if !ref_test!(inner, String) && !ref_test!(inner, StaticString) { return null; }
            let text: Nullable<String> = null;
            if name == 0 { text = current_string_lookup; }
            else { text = offset_to_string(name); }
            if ref_test!(text, null) { return null; }
            return fs_string_exotic_property(target, text as String);
        }

        // ToPropertyDescriptor failures throw, while an incompatible definition
        // is reported as false so callers can choose their own failure policy.
        fn fs_define_property(arguments: JSArgs) -> i32 {
            let target: anyref = first_argument_or_null(arguments);
            if is_primitive(target) { fs_invalid_descriptor(); }
            // ToPropertyKey precedes ToPropertyDescriptor, and may run user code.
            let key: anyref = ToPropertyKey(second_argument_or_null(arguments));
            let descriptor: anyref = null;
            if len!(arguments) >= 3 { descriptor = arguments[2]; }
            if is_primitive(descriptor) { fs_invalid_descriptor(); }

            // HasProperty/Get are intentionally ordered, and each Get occurs only
            // when its field is present; accessors may mutate the target.
            let has_enumerable: i32 = fs_has_named_property(descriptor, data!("enumerable"));
            let enumerable: i32 = 0;
            if has_enumerable { enumerable = is_true(ToBoolean(get_property_value(descriptor, data!("enumerable")))); }
            let has_configurable: i32 = fs_has_named_property(descriptor, data!("configurable"));
            let configurable: i32 = 0;
            if has_configurable { configurable = is_true(ToBoolean(get_property_value(descriptor, data!("configurable")))); }
            let has_value: i32 = fs_has_named_property(descriptor, data!("value"));
            let value: anyref = null;
            if has_value { value = get_property_value(descriptor, data!("value")); }
            let has_writable: i32 = fs_has_named_property(descriptor, data!("writable"));
            let writable: i32 = 0;
            if has_writable { writable = is_true(ToBoolean(get_property_value(descriptor, data!("writable")))); }
            let has_get: i32 = fs_has_named_property(descriptor, data!("get"));
            let getter: anyref = null;
            if has_get {
                getter = get_property_value(descriptor, data!("get"));
                if !ref_test!(getter, null) && !ref_test!(getter, Function) { fs_invalid_descriptor(); }
            }
            let has_set: i32 = fs_has_named_property(descriptor, data!("set"));
            let setter: anyref = null;
            if has_set {
                setter = get_property_value(descriptor, data!("set"));
                if !ref_test!(setter, null) && !ref_test!(setter, Function) { fs_invalid_descriptor(); }
            }
            return fs_apply_property_descriptor(
                target, key,
                has_enumerable, enumerable,
                has_configurable, configurable,
                has_value, value,
                has_writable, writable,
                has_get, getter,
                has_set, setter);
        }

        // Shared descriptor application path. Object.defineProperty passes
        // parsed locals directly; Object.defineProperties passes staged fields.
        // Keeping the common path scalar avoids allocating a record for the
        // ordinary single-property operation.
        fn fs_apply_property_descriptor(
            target: anyref, key: anyref,
            has_enumerable: i32, enumerable: i32,
            has_configurable: i32, configurable: i32,
            has_value: i32, value: anyref,
            has_writable: i32, writable: i32,
            has_get: i32, getter: anyref,
            has_set: i32, setter: anyref) -> i32 {
            let is_accessor: i32 = has_get || has_set;
            let is_data: i32 = has_value || has_writable;
            if is_accessor && is_data { fs_invalid_descriptor(); }
            if ref_test!(target, Object) && ref_test!(key, String) {
                let intrinsic: Nullable<Property> = fs_string_exotic_property(target as Object, key as String);
                if !ref_test!(intrinsic, null) {
                    let own: Property = intrinsic as Property;
                    if is_accessor || (has_configurable && configurable) || (has_writable && writable) { return 0; }
                    if has_enumerable && enumerable != ((own.flags & PROPERTY_ENUMERABLE) != 0) { return 0; }
                    if has_value && !fs_same_value(value, own.value) { return 0; }
                    return 1;
                }
            }

            if fs_is_uint8array(target) && ref_test!(key, String) {
                let index: i64 = fs_uint8array_index_key(key as String);
                if index != (-1 as i64) {
                    let view: Uint8ArrayRecord = fs_uint8array_record(target);
                    if !fs_uint8array_valid_index(view, index) { return 0; }
                    if is_accessor || (has_configurable && !configurable) || (has_enumerable && !enumerable) || (has_writable && !writable) { return 0; }
                    if has_value { fs_uint8array_set_index(view, index as f64, value); }
                    return 1;
                }
            }

            if ref_test!(target, Array) && ref_test!(key, String) {
                if get_data_offset_str((key as String).data) == data!("length") {
                    let array: Array = target as Array;
                    let new_length: i32 = array.length;
                    // ArraySetLength performs both numeric conversions before
                    // inspecting the current, potentially mutated descriptor.
                    if has_value { new_length = fs_array_checked_length(value); }
                    if is_accessor || (has_configurable && configurable) || (has_enumerable && enumerable) { return 0; }
                    if (array.length_writable & 1) == 0 {
                        if has_writable && writable { return 0; }
                        if has_value && new_length != array.length { return 0; }
                    }
                    let resized: i32 = 1;
                    if has_value && new_length != array.length { resized = fs_array_resize(array, new_length); }
                    if has_writable && !writable { array.length_writable = array.length_writable & -2; }
                    if !resized { return 0; }
                    return 1;
                }
                let array: Array = target as Array;
                if (array.length_writable & 1) == 0 {
                    let index: i64 = fs_array_index_key(key as String);
                    if index >= (array.length as i64) { return 0; }
                }
            }

            let existing: Nullable<Property>;
            if ref_test!(key, Symbol) { existing = get_own_property_sym(target, key as Symbol); }
            else { existing = get_own_property_str(target, key); }
            // Dense array elements have the ordinary default data descriptor;
            // synthesize it only when reflection actually asks for it.
            if ref_test!(existing, null) && ref_test!(target, Array) && ref_test!(key, String) {
                let array: Array = target as Array;
                let index: i64 = fs_array_index_key(key as String);
                if index >= (0 as i64) && index < (2147483647 as i64) {
                    if is_array_element_available(array, index as i32) {
                        let data: AnyrefArray = array.array;
                        existing = create_property(data[index as i32]);
                    }
                }
            }
            if ref_test!(existing, null) && !fs_is_extensible(target) { return 0; }
            let flags: i32 = 0;
            let result_value: anyref = null;
            let was_accessor: i32 = 0;
            if !ref_test!(existing, null) {
                let old: Property = existing as Property;
                flags = old.flags;
                result_value = old.value;
                was_accessor = ref_test!(old.value, AccessorMethod);
                if flags & PROPERTY_CONFIGURABLE == 0 {
                    if has_configurable && configurable { return 0; }
                    if has_enumerable && enumerable != ((flags & PROPERTY_ENUMERABLE) != 0) { return 0; }
                    if (is_accessor && !was_accessor) || (is_data && was_accessor) { return 0; }
                    if was_accessor {
                        let old_accessor: AccessorMethod = old.value as AccessorMethod;
                        if has_get && !fs_same_value(getter, old_accessor.get) { return 0; }
                        if has_set && !fs_same_value(setter, old_accessor.set) { return 0; }
                    } else if flags & PROPERTY_WRITABLE == 0 {
                        if has_writable && writable { return 0; }
                        if has_value && !fs_same_value(value, old.value) { return 0; }
                    }
                }
            }
            if has_enumerable {
                flags = flags & 253;
                if enumerable { flags = flags | PROPERTY_ENUMERABLE; }
            }
            if has_configurable {
                flags = flags & 251;
                if configurable { flags = flags | PROPERTY_CONFIGURABLE; }
            }
            if is_accessor || (was_accessor && !is_data) {
                let get_fn: Nullable<Function> = null;
                let set_fn: Nullable<Function> = null;
                if was_accessor {
                    get_fn = (result_value as AccessorMethod).get;
                    set_fn = (result_value as AccessorMethod).set;
                }
                if has_get { if ref_test!(getter, Function) { get_fn = getter as Function; } else { get_fn = null; } }
                if has_set { if ref_test!(setter, Function) { set_fn = setter as Function; } else { set_fn = null; } }
                flags = (flags & 254) | PROPERTY_IS_GETTER | PROPERTY_IS_SETTER;
                result_value = AccessorMethod { get: get_fn, set: set_fn };
            } else {
                if was_accessor { result_value = null; flags = flags & 230; }
                if has_value { result_value = value; }
                if has_writable {
                    flags = flags & 254;
                    if writable { flags = flags | PROPERTY_WRITABLE; }
                }
            }
            let property: Property = Property { value: result_value, flags: flags, key: 0 };
            if ref_test!(target, Array) && ref_test!(key, String) {
                let index: i64 = fs_array_index_key(key as String);
                if index >= (0 as i64) && index < (2147483647 as i64) {
                    let array: Array = target as Array;
                    if index >= (array.length as i64) { array_set_length(array, (index as i32) + 1); }
                    // An exceptional descriptor lives in the map. A hole in
                    // dense storage prevents the fast path from bypassing it.
                    let data: AnyrefArray = array.array;
                    let hole: i31ref = 3 as i31ref;
                    data[index as i32] = hole;
                }
            }
            if ref_test!(key, Symbol) { set_property_sym(target, key as Symbol, property); }
            else { set_property_str(target, key, property); }
            return 1;
        }

        fn Object_defineProperty(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            if !fs_define_property(arguments) { fs_invalid_descriptor(); }
            return first_argument_or_null(arguments);
        }

        fn Reflect_defineProperty(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return new_boolean(fs_define_property(arguments));
        }

        fn Reflect_get(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            if !is_object(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Reflect.get requires an object")));
            }
            let key: anyref = ToPropertyKey(second_argument_or_null(arguments));
            let receiver: anyref = target;
            if len!(arguments) >= 3 { receiver = arguments[2]; }
            let symbol: i32 = ref_test!(key, Symbol);
            let index: i64 = -1 as i64;
            let index_ready: i32 = 0;
            let offset: i32 = 0;
            if !symbol {
                let text: String = key as String;
                offset = get_data_offset_str(text.data);
            }
            let current: anyref = target;
            while !ref_test!(current, null) {
                if !symbol && ref_test!(current, Object) {
                    let object: Object = current as Object;
                    let inner: anyref = object.value;
                    if fs_is_uint8array(current) {
                        let typed_index: i64 = fs_uint8array_index_key(key as String);
                        if typed_index != (-1 as i64) { return fs_uint8array_get_index(inner as Uint8ArrayRecord, typed_index as f64); }
                    }
                    if ref_test!(inner, String) {
                        let string: String = inner as String;
                        if offset == data!("length") { return new_number(string.length as f64); }
                        if !index_ready { index = fs_array_index_key(key as String); index_ready = 1; }
                        if index >= (0 as i64) && index < (string.length as i64) {
                            return get_string_character(string, index as i32);
                        }
                    }
                    let map: PropertyMap = object.properties;
                    if !ref_test!(map.shape, null) {
                        let slot: i32 = fs_compact_slot(map, offset);
                        if slot >= 0 { let values: PropertyValuesArray = map.values; return values[slot]; }
                    }
                }
                if !symbol && ref_test!(current, Array) && offset == data!("length") {
                    return new_number((current as Array).length as f64);
                }
                let property: Nullable<Property> = null;
                if symbol { property = get_own_property_sym(current, key as Symbol); }
                else { property = get_own_property_str(current, key); }
                if !ref_test!(property, null) { return get_value_of_property(property, receiver); }
                if !symbol && ref_test!(current, Array) {
                    if !index_ready { index = fs_array_index_key(key as String); index_ready = 1; }
                    let array: Array = current as Array;
                    if index >= (0 as i64) && index < (2147483647 as i64) {
                        if is_array_element_available(array, index as i32) {
                            let values: AnyrefArray = array.array;
                            return values[index as i32];
                        }
                    }
                }
                if ref_test!(current, Array) { current = (current as Array).own_prototype; }
                else { current = get_own_prototype(current); }
            }
            return null;
        }

        fn Reflect_getOwnPropertyDescriptor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            if !is_object(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Reflect.getOwnPropertyDescriptor requires an object")));
            }
            let key: anyref = ToPropertyKey(second_argument_or_null(arguments));
            return fs_get_own_property_descriptor(target, key);
        }

        fn Reflect_ownKeys(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            if !is_object(target) {
                throw!(JSException, create_error(
                    data!("TypeError"),
                    create_string_from_array("Reflect.ownKeys requires an object"),
                ));
            }

            let names: StringArray = get_own_property_names(target);
            let maybe_properties: Nullable<PropertyMap> = fs_existing_propertymap(target);
            let mut own_symbol_entries_local: Nullable<SymPropertyEntriesArray> = null;
            let mut symbol_count: i32 = 0;
            if !ref_test!(maybe_properties, null) {
                let properties: PropertyMap = maybe_properties as PropertyMap;
                if !ref_test!(properties.interner, null) {
                    let interner: Interner = properties.interner as Interner;
                    own_symbol_entries_local = interner.sym_entries;
                    symbol_count = interner.sym_size;
                }
            }

            let result: Array = create_array(len!(names) + symbol_count);
            let output: AnyrefArray = result.array;
            let mut index: i32 = 0;
            while index < len!(names) {
                output[index] = names[index];
                index += 1;
            }
            if !ref_test!(own_symbol_entries_local, null) {
                let symbol_entries: SymPropertyEntriesArray = own_symbol_entries_local as SymPropertyEntriesArray;
                let mut symbol_index: i32 = 0;
                while symbol_index < symbol_count {
                    let entry: SymPropertyMapEntry = symbol_entries[symbol_index] as SymPropertyMapEntry;
                    output[index] = entry.key;
                    index += 1;
                    symbol_index += 1;
                }
            }
            return result;
        }

        fn Reflect_has(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return operator_in(second_argument_or_null(arguments), first_argument_or_null(arguments));
        }

        fn Reflect_deleteProperty(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            if !is_object(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Reflect.deleteProperty requires an object")));
            }
            return fs_delete_property_raw(target, second_argument_or_null(arguments));
        }

        // Ordinary [[Set]] with an explicit receiver. Returning a status here
        // keeps Reflect.set independent of the caller's strict mode, while
        // setter and key-conversion exceptions propagate normally.
        fn Reflect_set(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            if !is_object(target) { fs_invalid_descriptor(); }
            let key: anyref = ToPropertyKey(second_argument_or_null(arguments));
            let value: anyref = null;
            if len!(arguments) >= 3 { value = arguments[2]; }
            let receiver: anyref = target;
            if len!(arguments) >= 4 { receiver = arguments[3]; }
            if fs_is_uint8array(target) && ref_test!(key, String) {
                let index: i64 = fs_uint8array_index_key(key as String);
                if index != (-1 as i64) {
                    let view: Uint8ArrayRecord = fs_uint8array_record(target);
                    let same: i32 = 0;
                    if ref_test!(receiver, Object) { same = (target as Object) == (receiver as Object); }
                    if same { fs_uint8array_set_index(view, index as f64, value); return new_boolean(1); }
                    if !fs_uint8array_valid_index(view, index) { return new_boolean(1); }
                }
            }
            // Array.length is an intrinsic writable data property. Its common
            // default-receiver case can perform ArraySetLength directly, without
            // constructing temporary Property and Number objects.
            if len!(arguments) < 4 && ref_test!(target, Array) && ref_test!(key, String) {
                if get_data_offset_str((key as String).data) == data!("length") {
                    let array: Array = target as Array;
                    if (array.length_writable & 1) == 0 { return new_boolean(0); }
                    let requested: i32 = fs_array_checked_length(value);
                    if (array.length_writable & 1) == 0 { return new_boolean(requested == array.length); }
                    return new_boolean(fs_array_resize(array, requested));
                }
            }
            // An existing compact own property is an ordinary writable data
            // property. The common default-receiver update therefore needs no
            // descriptor materialization or allocation.
            if len!(arguments) < 4 && ref_test!(target, Object) && ref_test!(key, String) && !ref_test!(value, AccessorMethod) {
                let map: PropertyMap = (target as Object).properties;
                let offset: i32 = get_data_offset_str((key as String).data);
                let slot: i32 = fs_compact_slot(map, offset);
                if slot >= 0 {
                    let values: PropertyValuesArray = map.values;
                    values[slot] = value;
                    return new_boolean(1);
                }
            }
            return new_boolean(fs_reflect_set(target, key, value, receiver));
        }

        fn fs_reflect_set(target: anyref, key: anyref, value: anyref, receiver: anyref) -> i32 {
            let symbol: i32 = ref_test!(key, Symbol);
            let index: i64 = -1 as i64;
            let length_key: i32 = 0;
            if !symbol {
                index = fs_array_index_key(key as String);
                length_key = get_data_offset_str((key as String).data) == data!("length");
            }

            // Walk the target's prototype chain. Dense array elements do not
            // have Property objects; check them without materializing one.
            let current: anyref = target;
            let mut descriptor: Nullable<Property> = null;
            let found: i32 = 0;
            while !ref_test!(current, null) && !found {
                if symbol { descriptor = get_own_property_sym(current, key as Symbol); }
                else { descriptor = get_own_property_str(current, key); }
                if !ref_test!(descriptor, null) { found = 1; }
                else if ref_test!(current, Array) && index >= (0 as i64) && index < (2147483647 as i64) {
                    if is_array_element_available(current as Array, index as i32) { found = 1; }
                }
                if !found { current = get_own_prototype(current); }
            }

            if !ref_test!(descriptor, null) {
                let desc: Property = descriptor as Property;
                if ref_test!(desc.value, AccessorMethod) {
                    let setter: Nullable<Function> = (desc.value as AccessorMethod).set;
                    if ref_test!(setter, null) { return 0; }
                    call_function(setter as Function, receiver, create_arguments_1(value), null);
                    return 1;
                }
                if desc.flags & PROPERTY_WRITABLE == 0 { return 0; }
            }
            if !is_object(receiver) { return 0; }

            // OrdinarySet on a distinct integer-indexed receiver must update
            // its live element, not a temporary reflected descriptor.
            if fs_is_uint8array(receiver) && !symbol {
                let receiver_index: i64 = fs_uint8array_index_key(key as String);
                if receiver_index != (-1 as i64) {
                    let view: Uint8ArrayRecord = fs_uint8array_record(receiver);
                    if !fs_uint8array_valid_index(view, receiver_index) { return 0; }
                    fs_uint8array_set_index(view, receiver_index as f64, value);
                    return 1;
                }
            }

            let own: Nullable<Property> = null;
            if symbol { own = get_own_property_sym(receiver, key as Symbol); }
            else { own = get_own_property_str(receiver, key); }
            if !ref_test!(own, null) {
                let prop: Property = own as Property;
                if ref_test!(prop.value, AccessorMethod) || prop.flags & PROPERTY_WRITABLE == 0 { return 0; }
                if ref_test!(receiver, Array) && length_key {
                    let array: Array = receiver as Array;
                    // Value conversion can make length non-writable, so re-read
                    // the live flag after both required numeric conversions.
                    let requested: i32 = fs_array_checked_length(value);
                    if (array.length_writable & 1) == 0 { return requested == array.length; }
                    return fs_array_resize(array, requested);
                }
                prop.value = value;
                if ref_test!(receiver, Array) && index >= (0 as i64) && index < (2147483647 as i64) {
                    let array: Array = receiver as Array;
                    let data: AnyrefArray = array.array;
                    if index < (array.length as i64) {
                        if !is_empty(data[index as i32]) { data[index as i32] = value; }
                    }
                }
                return 1;
            }

            if ref_test!(receiver, Array) && index >= (0 as i64) && index < (2147483647 as i64) {
                let array: Array = receiver as Array;
                let i: i32 = index as i32;
                // A dense element is an existing own property even though it
                // has no materialized descriptor in the property map.
                if is_array_element_available(array, i) {
                    let data: AnyrefArray = array.array;
                    data[i] = value;
                    return 1;
                }
            }
            if !fs_is_extensible(receiver) { return 0; }
            if ref_test!(receiver, Array) && index >= (0 as i64) && index < (2147483647 as i64) {
                let array: Array = receiver as Array;
                let i: i32 = index as i32;
                if i >= array.length {
                    if (array.length_writable & 1) == 0 { return 0; }
                    array_set_length(array, i + 1);
                }
                let data: AnyrefArray = array.array;
                data[i] = value;
                return 1;
            }
            let property: Property = create_property(value);
            if symbol { set_property_sym(receiver, key as Symbol, property); }
            else { set_property_str(receiver, key, property); }
            return 1;
        }

        fn get_super() -> anyref {
            return get_own_prototype(current_home_object);
        }

        fn is_primitive(value: anyref) -> i32 {
            return ref_test!(value, Number) || ref_test!(value, String) || ref_test!(value, StaticString) || ref_test!(value, i31ref) || ref_test!(value, BigInt) || ref_test!(value, null) || ref_test!(value, Symbol);
        }

        fn is_object(value: anyref) -> i32 {
            if ref_test!(value, null) {
                return 0;
            }

            if ref_test!(value, Object) || ref_test!(value, ArgumentsObject) || ref_test!(value, GlobalThis) || ref_test!(value, Function) || ref_test!(value, Promise) || ref_test!(value, Array) || ref_test!(value, AsyncGenerator) || ref_test!(value, Generator) {
                return 1;
            }

            return 0;
        }

        fn get_iterator(target: anyref) -> anyref {
            if is_null_or_undefined(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Value is not iterable")));
            }
            let iterator_func: anyref = get_property_value_sym(target, symbol_iterator as Symbol);
            if !ref_test!(iterator_func, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator method is not callable")));
            }
            let iterator: anyref = call_function(iterator_func, target, create_arguments_0(), null);
            if !is_object(iterator) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator is not an object")));
            }
            return iterator;
        }

        // GetIteratorFromMethod retrieves next once; callability is checked
        // only when the iteration step calls the cached value.
        fn get_iterator_next_method(iterator: anyref) -> anyref {
            return get_property_value(iterator, data!("next"));
        }

        fn get_iterator_next(iterator: anyref, next_func: anyref) -> anyref {
            if !ref_test!(next_func, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator next is not callable")));
            }
            let result: anyref = call_function(next_func, iterator, create_arguments_0(), null);
            if !is_object(result) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator result is not an object")));
            }
            return result;
        }

        // Yield* obtains the optional protocol methods only when the
        // corresponding abrupt completion reaches the delegated suspension.
        // Return null for a missing method, but validate present methods at
        // lookup time to preserve GetMethod's observable ordering.
        fn fs_get_iterator_throw_method(iterator: anyref) -> anyref {
            let method: anyref = get_property_value(iterator, data!("throw"));
            if is_null_or_undefined(method) { return null; }
            if !ref_test!(method, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator throw is not callable")));
            }
            return method;
        }

        fn fs_get_iterator_return_method(iterator: anyref) -> anyref {
            let method: anyref = get_property_value(iterator, data!("return"));
            if is_null_or_undefined(method) { return null; }
            if !ref_test!(method, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator return is not callable")));
            }
            return method;
        }

        // Delegated next/throw/return methods all receive one argument and
        // the iterator as their receiver. Their result is checked before any
        // done/value property access takes place.
        fn fs_iterator_call_with_value(iterator: anyref, method: anyref, value: anyref) -> anyref {
            if !ref_test!(method, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator method is not callable")));
            }
            let result: anyref = call_function(method, iterator, create_arguments_1(value), null);
            if !is_object(result) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator result is not an object")));
            }
            return result;
        }

        fn fs_yield_star_missing_throw() {
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator does not provide a throw method")));
        }

        // IteratorClose calls return only on abrupt completion after an item is
        // obtained. On a throw completion, even return lookup/call errors are
        // suppressed in favour of the original exception.
        fn fs_iterator_close(iterator: anyref, throwing: i32) {
            if throwing {
                try {
                    fs_iterator_close_inner(iterator);
                } catch(JSException, ignored: anyref) {
                    // The prior throw wins over the close error.
                }
            } else {
                fs_iterator_close_inner(iterator);
            }
        }

        fn fs_iterator_close_inner(iterator: anyref) {
            let method: anyref = get_property_value(iterator, data!("return"));
            if is_null_or_undefined(method) { return; }
            if !ref_test!(method, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator return is not callable")));
            }
            let result: anyref = call_function(method, iterator, create_arguments_0(), null);
            if is_primitive(result) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator return result is not an object")));
            }
        }

        fn is_iterator_done(result: anyref) -> i32 {
            let done: anyref = get_property_value(result, data!("done"));

            return cast_ref_to_i32_bool(done);
        }

        fn get_iterator_result_value(result: anyref) -> anyref {
            return get_property_value(result, data!("value"));
        }

        // Array/call spread uses a private dense Array builder so appends do
        // not consult mutable Array.prototype methods and can grow without
        // copying the accumulated prefix at every element.
        fn fs_spread_append(target: Array, value: anyref) {
            let index: i32 = target.length;
            if index == 2147483647 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Too many spread elements")));
            }
            array_set_length(target, index + 1);
            let elements: AnyrefArray = target.array;
            elements[index] = value;
        }

        fn fs_spread_append_hole(target: Array) {
            let index: i32 = target.length;
            if index == 2147483647 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Too many array literal elements")));
            }
            array_set_length(target, index + 1);
        }

        fn fs_spread_into_array(target: Array, source: anyref) {
            let iterator: anyref = get_iterator(source);
            let next_method: anyref = get_iterator_next_method(iterator);
            while 1 {
                let step: anyref = get_iterator_next(iterator, next_method);
                if is_iterator_done(step) { return; }
                let value: anyref = get_iterator_result_value(step);
                fs_spread_append(target, value);
            }
            return;
        }

        fn fs_spread_array_to_arguments(source: Array) -> JSArgs {
            let length: i32 = source.length;
            let elements: AnyrefArray = source.array;
            // The builder uses AnyrefArray while call frames use JSArgs, so
            // transfer is not type-safe here. Copy the contiguous values in
            // bulk, then detach the temporary builder to release its roots.
            let result: JSArgs = [null; length];
            if length != 0 { array_copy(JSArgs, AnyrefArray, result, 0, elements, 0, length); }
            source.array = fs_empty_array_elements;
            source.length = 0;
            return result;
        }

        fn Array_length(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            // TODO: can this be anything else?
            let array: Array = this as Array;

            return new_number(array.length as f64);
        }

        // Kept separate from the legacy getter entry point so direct primitive
        // reads share the optional immutable-string length-box cache.
        fn fs_primitive_string_length(this: anyref) -> anyref {
            if ref_test!(this, String) { return new_number((this as String).length as f64); }
            if ref_test!(this, StaticString) { return new_number((this as StaticString).length as f64); }
            return new_number(0 as f64);
        }

        fn String_length(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_primitive_string_length(this);
        }

        fn fs_array_checked_length(value: anyref) -> i32 {
            // ToUint32 and ToNumber are separate observable conversions.
            let low: i32 = ToInt32(value);
            let unsigned: f64 = low as f64;
            if low < 0 { unsigned = unsigned + 4294967296.0; }
            let number: Number = ToNumber(value);
            if number.value != unsigned {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid array length")));
            }
            // Dense storage currently uses a signed i32 length; sparse lengths
            // above that limit remain an explicit runtime limitation.
            return (unsigned as i64) as i32;
        }

        fn ArraySetLength(array: Array, value: anyref, throw_on_failure: i32) -> anyref {
            let new_length: i32 = fs_array_checked_length(value);
            if (array.length_writable & 1) == 0 && new_length != array.length {
                if throw_on_failure { fs_invalid_descriptor(); }
                fs_assignment_rejected();
                return array;
            }
            if !fs_array_resize(array, new_length) {
                if throw_on_failure { fs_invalid_descriptor(); }
                fs_assignment_rejected();
            }
            return array;
        }

        fn JAWSM_TrySetArrayLength(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let target: anyref = first_argument_or_null(arguments);
            if ref_test!(target, Array) {
                // Let the JS builtin's throwing fallback handle a read-only
                // length without allocating a descriptor in the common case.
                if ((target as Array).length_writable & 1) == 0 { return new_boolean(0); }
                ArraySetLength(target as Array, second_argument_or_null(arguments), 1);
                return new_boolean(1);
            }
            // Array-like objects retain the JS property/setter fallback.
            return new_boolean(0);
        }

        // Array index descriptors may live in the optional property map.
        // Delete configurable indices on shrink and stop at the highest
        // non-configurable index, as required by ArraySetLength.
        fn fs_array_resize(array: Array, requested: i32) -> i32 {
            if requested < 0 || requested >= array.length || (ref_test!(array.properties, null) && array.length_writable & 6 == 0) {
                array_set_length(array, requested);
                return 1;
            }
            let map: PropertyMap = fs_ensure_propertymap(array) as PropertyMap;
            fs_materialize_propertymap(map);
            let old_length: i32 = array.length;
            let limit: i32 = requested;
            let blocked: i32 = 0;
            // Sealed dense slots are nonconfigurable without materialized descriptors.
            if array.length_writable & 6 != 0 {
                let dense_index: i32 = old_length;
                while dense_index > requested {
                    dense_index -= 1;
                    if is_array_element_available(array, dense_index) {
                        limit = dense_index + 1;
                        blocked = 1;
                        break;
                    }
                }
            }
            let i: i32 = 0;
            while i < map.size {
                let entries: PropertyEntriesArray = map.entries;
                let property: Property = entries[i] as Property;
                let text: Nullable<String> = null;
                if property.key < 0 { text = get_interned_string_by_key(map.interner, property.key); }
                else { text = offset_to_string(property.key); }
                if !ref_test!(text, null) {
                    let index: i64 = fs_array_index_key(text as String);
                    if index >= (requested as i64) && index < (old_length as i64) && property.flags & PROPERTY_CONFIGURABLE == 0 {
                        if index >= (limit as i64) { limit = (index as i32) + 1; }
                        blocked = 1;
                    }
                }
                i += 1;
            }
            i = 0;
            while i < map.size {
                let entries: PropertyEntriesArray = map.entries;
                let property: Property = entries[i] as Property;
                let text: Nullable<String> = null;
                if property.key < 0 { text = get_interned_string_by_key(map.interner, property.key); }
                else { text = offset_to_string(property.key); }
                let index: i64 = -1 as i64;
                if !ref_test!(text, null) { index = fs_array_index_key(text as String); }
                if index >= (limit as i64) && index < (old_length as i64) {
                    propertymap_delete(map, property.key);
                } else { i += 1; }
            }
            array_set_length(array, limit);
            return !blocked;
        }

        fn array_set_length(array: Array, new_length: i32) -> Array {
            let empty: i31ref = 3 as i31ref;
            if new_length < 0 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid array length")));
            }
            let old_length: i32 = array.length;
            if new_length == old_length { return array; }
            if new_length == 0 {
                array.array = fs_empty_array_elements;
                array.length = 0;
                return array;
            }
            let old_array: AnyrefArray = array.array;
            let capacity: i32 = len!(old_array);
            // Inactive cells are always holes, including after truncation, so
            // regrowth within capacity needs no allocation or initialization.
            if new_length <= capacity && new_length >= capacity / 2 {
                if new_length < old_length {
                    array_fill(AnyrefArray, old_array, new_length, empty, old_length - new_length);
                }
                array.length = new_length;
                return array;
            }
            // Reserve 25% on incremental growth; bulk growth starts near the
            // requested size. Use i64 arithmetic before narrowing the reserve.
            let new_capacity: i32 = new_length;
            if new_length > capacity {
                let grown: i64 = (capacity as i64) + ((capacity / 4) as i64);
                if grown <= 2147483647 && grown > (new_length as i64) {
                    new_capacity = grown as i32;
                }
            }
            // Wasmtime's 20-byte header and 16-byte allocation alignment leave
            // room for these extra reference slots without more physical bytes.
            new_capacity = new_capacity | 3;
            let new_array: AnyrefArray = [empty; new_capacity];
            let stop: i32 = old_length;
            if new_length < old_length { stop = new_length; }
            array_copy(AnyrefArray, AnyrefArray, new_array, 0, old_array, 0, stop);
            array.array = new_array;
            array.length = new_length;
            return array;
        }

        fn is_infinity(number: Number) -> i32 {
            return number.value == f64::INFINITY || number.value == f64::NEG_INFINITY;
        }

        fn is_nan(number: Number) -> i32 {
            return number.value != number.value;
        }

        fn is_integer(number: Number) -> i32 {
            let value: f64 = number.value;
            return value == floor!(value);
        }

        fn fs_require_call(meta: anyref) {
            if is_new_target(meta) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Function is not a constructor")));
            }
        }

        fn Global_isNaN(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return new_boolean(is_nan(ToNumber(first_argument_or_null(arguments))));
        }

        fn Global_isFinite(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let number: Number = ToNumber(first_argument_or_null(arguments));
            return new_boolean(!is_nan(number) && !is_infinity(number));
        }

        fn Number_isNaN(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: anyref = first_argument_or_null(arguments);
            if !ref_test!(value, Number) { return new_boolean(0); }
            return new_boolean(is_nan(value as Number));
        }

        fn Number_isFinite(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: anyref = first_argument_or_null(arguments);
            if !ref_test!(value, Number) { return new_boolean(0); }
            let number: Number = value as Number;
            return new_boolean(!is_nan(number) && !is_infinity(number));
        }

        fn Number_isInteger(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: anyref = first_argument_or_null(arguments);
            if !ref_test!(value, Number) { return new_boolean(0); }
            let number: Number = value as Number;
            return new_boolean(!is_nan(number) && !is_infinity(number) && is_integer(number));
        }

        fn Number_isSafeInteger(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: anyref = first_argument_or_null(arguments);
            if !ref_test!(value, Number) { return new_boolean(0); }
            let number: Number = value as Number;
            let maximum: f64 = 9007199254740991.0;
            return new_boolean(is_integer(number) && number.value >= -maximum && number.value <= maximum);
        }

        fn ToInteger(target: anyref) -> Number {
            let number: Number = ToNumber(target);
            let value: f64 = number.value;
            if is_nan(number) {
                return new_number(0 as f64);
            }

            // Primitive Number boxes may be shared by aliases. Conversion
            // must not mutate the caller's value (e.g. the index of Array.at).
            return new_number(trunc!(value));
        }

        fn min_i32(val1: i32, val2: i32) -> i32 {
            if val1 < val2 {
                return val1;
            }
            return val2;
        }

        fn min(val1: f64, val2: f64) -> f64 {
            if val1 < val2 {
                return val1;
            }
            return val2;
        }

        fn max(val1: f64, val2: f64) -> f64 {
            if val1 > val2 {
                return val1;
            }
            return val2;
        }

        fn min_num(val1: Number, val2: Number) -> Number {
            if val1.value < val2.value {
                return val1;
            }
            return val2;
        }

        fn max_num(val1: Number, val2: Number) -> Number {
            if val1.value > val2.value {
                return val1;
            }
            return val2;
        }

        fn JAWSM_DoesNotExceedSafeInteger(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return DoesNotExceedSafeInteger(first_argument_or_null(arguments) as Number);
        }

        fn DoesNotExceedSafeInteger(num: Number) -> Number {
            if num.value > SAFE_INTEGER {
                let error: anyref = create_error(data!("TypeError"), create_string_from_array("Maximum allowed index exceeded"));
                throw!(JSException, error);
            }

            return num;
        }

        fn JAWSM_LengthOfArrayLike(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return LengthOfArrayLike(first_argument_or_null(arguments));
        }

        fn LengthOfArrayLike(obj: anyref) -> Number {
            return ToLength(get_property_value(obj, data!("length")));
        }

        fn JAWSM_ToLength(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return ToLength(first_argument_or_null(arguments));
        }

        fn ToLength(value: anyref) -> Number {
            let number: Number = ToIntegerOrInfinity(value);
            if number.value > 0 as f64 {
                return new_number(min(number.value, SAFE_INTEGER));
            }

            return new_number(0 as f64);
        }

        fn JAWSM_ToAbsoluteIndex(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return ToAbsoluteIndex(first_argument_or_null(arguments), second_argument_or_null(arguments) as Number);
        }

        fn ToAbsoluteIndex(index: anyref, length: Number) -> Number {
            let integer: Number = ToIntegerOrInfinity(index);
            if integer.value < 0 as f64 {
                return new_number(max(integer.value + length.value, 0 as f64));
            }

            return min_num(integer, length);
        }

        // ToIndex returns an exact nonnegative integer. This storage backend
        // currently supports i32-sized allocations; larger valid ECMA indices
        // fail as allocation limits rather than wrapping or trapping.
        fn fs_binary_to_index(value: anyref) -> i32 {
            if ref_test!(value, null) { return 0; }
            let integer: Number = ToIntegerOrInfinity(value);
            if integer.value < 0.0 || integer.value > (2147483647 as f64) || is_infinity(integer) {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid byte index")));
            }
            return integer.value as i32;
        }

        fn fs_arraybuffer_record(value: anyref) -> ArrayBufferRecord {
            if ref_test!(value, Object) {
                let record: anyref = (value as Object).value;
                if ref_test!(record, ArrayBufferRecord) { return record as ArrayBufferRecord; }
            }
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer receiver required")));
        }

        fn fs_arraybuffer_detach(record: ArrayBufferRecord) {
            record.bytes = fs_empty_binary_bytes;
            record.detached = 1;
        }

        fn fs_arraybuffer_copy_index(value: anyref) -> i32 {
            if !ref_test!(value, Number) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer copy index must be a Number")));
            }
            let number: f64 = (value as Number).value;
            if number < 0.0 || number > (2147483647 as f64) || number != floor!(number) {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid ArrayBuffer copy index")));
            }
            return number as i32;
        }

        // Internal guest helper for ArrayBuffer.prototype.slice. Both byte
        // ranges are validated before the Wasm array.copy operation, which
        // defines overlap-safe semantics when source and target are identical.
        fn JAWSM_ArrayBufferCopyBytes(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            if len!(arguments) < 5 {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer copy arguments required")));
            }
            let source: ArrayBufferRecord = fs_arraybuffer_record(arguments[0]);
            if source.detached != 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer is detached"))); }
            let source_start: i32 = fs_arraybuffer_copy_index(arguments[1]);
            let target: ArrayBufferRecord = fs_arraybuffer_record(arguments[2]);
            if target.detached != 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer is detached"))); }
            let target_start: i32 = fs_arraybuffer_copy_index(arguments[3]);
            let count: i32 = fs_arraybuffer_copy_index(arguments[4]);
            let source_bytes: ArrayBufferBytes = source.bytes;
            let target_bytes: ArrayBufferBytes = target.bytes;
            let source_length: i32 = len!(source_bytes);
            let target_length: i32 = len!(target_bytes);
            if source_start > source_length || count > source_length - source_start ||
                target_start > target_length || count > target_length - target_start {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("ArrayBuffer copy range out of bounds")));
            }
            if count != 0 {
                array_copy(ArrayBufferBytes, ArrayBufferBytes, target_bytes, target_start, source_bytes, source_start, count);
            }
            return null;
        }

        fn fs_dataview_record(value: anyref) -> DataViewRecord {
            if ref_test!(value, Object) {
                let record: anyref = (value as Object).value;
                if ref_test!(record, DataViewRecord) {
                    let view: DataViewRecord = record as DataViewRecord;
                    if view.length_tracking & 8 != 0 { return view; }
                }
            }
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("DataView receiver required")));
        }

        fn fs_binary_prototype(meta: anyref, fallback: anyref) -> anyref {
            let new_target: anyref = (meta as FunctionMetadata).new_target;
            let prototype: anyref = get_property_value(new_target, data!("prototype"));
            if is_object(prototype) { return prototype; }
            return fallback;
        }

        fn ArrayBuffer_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            if !is_new_target(meta) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer requires new"))); }
            let length: i32 = fs_binary_to_index(first_argument_or_null(arguments));
            let maximum: i32 = length;
            let resizable: i32 = 0;
            if len!(arguments) > 1 {
                let options: anyref = arguments[1];
                if is_object(options) {
                    let requested: anyref = get_property_value(options, data!("maxByteLength"));
                    if !ref_test!(requested, null) {
                        maximum = fs_binary_to_index(requested);
                        resizable = 1;
                        if maximum < length { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid maximum byte length"))); }
                    }
                }
            }
            let prototype: anyref = fs_binary_prototype(meta, global_arraybuffer_prototype);
            let bytes: ArrayBufferBytes = [0; length];
            let result: Object = create_object();
            result.own_prototype = prototype;
            result.value = ArrayBufferRecord { bytes: bytes, max_byte_length: maximum, resizable: resizable, detached: 0 };
            return result;
        }

        fn ArrayBuffer_byteLength(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let record: ArrayBufferRecord = fs_arraybuffer_record(this);
            if record.detached != 0 { return new_number(0 as f64); }
            let bytes: ArrayBufferBytes = record.bytes;
            return new_number(len!(bytes) as f64);
        }
        fn ArrayBuffer_maxByteLength(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let record: ArrayBufferRecord = fs_arraybuffer_record(this);
            if record.detached != 0 { return new_number(0 as f64); }
            let bytes: ArrayBufferBytes = record.bytes;
            if record.resizable == 0 { return new_number(len!(bytes) as f64); }
            return new_number(record.max_byte_length as f64);
        }
        fn ArrayBuffer_resizable(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return new_boolean(fs_arraybuffer_record(this).resizable);
        }
        fn ArrayBuffer_detached(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return new_boolean(fs_arraybuffer_record(this).detached);
        }
        fn fs_arraybuffer_copy_and_detach(this: anyref, new_length_argument: anyref, preserve_resizability: i32) -> Object {
            let source: ArrayBufferRecord = fs_arraybuffer_record(this);
            let new_length: i32 = 0;
            if ref_test!(new_length_argument, null) {
                if source.detached != 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer is detached"))); }
                let current_bytes: ArrayBufferBytes = source.bytes;
                new_length = len!(current_bytes);
            } else {
                new_length = fs_binary_to_index(new_length_argument);
            }
            // ToIndex can run user code, including a nested transfer.
            if source.detached != 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer is detached"))); }
            let keep_resizable: i32 = preserve_resizability != 0 && source.resizable != 0;
            let max_byte_length: i32 = new_length;
            if keep_resizable { max_byte_length = source.max_byte_length; }
            if new_length > max_byte_length { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Maximum byte length exceeded"))); }
            let source_bytes: ArrayBufferBytes = source.bytes;
            let source_length: i32 = len!(source_bytes);
            let copy_length: i32 = source_length;
            if new_length < copy_length { copy_length = new_length; }
            let target_bytes: ArrayBufferBytes = fs_empty_binary_bytes;
            if new_length == source_length {
                // The source is detached immediately below, so an exact-size
                // transfer can move the backing array without copying it.
                target_bytes = source_bytes;
            } else if new_length != 0 {
                target_bytes = [0; new_length];
                if copy_length != 0 { array_copy(ArrayBufferBytes, ArrayBufferBytes, target_bytes, 0, source_bytes, 0, copy_length); }
            }
            let target: Object = create_object();
            target.own_prototype = global_arraybuffer_prototype;
            target.value = ArrayBufferRecord { bytes: target_bytes, max_byte_length: max_byte_length, resizable: keep_resizable, detached: 0 };
            fs_arraybuffer_detach(source);
            return target;
        }
        fn ArrayBuffer_transfer(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_arraybuffer_copy_and_detach(this, first_argument_or_null(arguments), 1);
        }
        fn ArrayBuffer_transfer_to_fixed_length(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_arraybuffer_copy_and_detach(this, first_argument_or_null(arguments), 0);
        }
        fn ArrayBuffer_resize(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let record: ArrayBufferRecord = fs_arraybuffer_record(this);
            // Only resizable ArrayBuffers have [[ArrayBufferMaxByteLength]].
            // Require that slot before the observable ToIndex conversion.
            if record.resizable == 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Buffer is not resizable"))); }
            let new_length: i32 = fs_binary_to_index(first_argument_or_null(arguments));
            if record.detached != 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer is detached"))); }
            if new_length > record.max_byte_length { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Maximum byte length exceeded"))); }
            // Allocation occurs only for an actual resize; views retain the
            // record and thus observe the new buffer without copying aliases.
            let old: ArrayBufferBytes = record.bytes;
            let old_length: i32 = len!(old);
            if new_length != old_length {
                let next: ArrayBufferBytes = [0; new_length];
                let copy_length: i32 = old_length;
                if new_length < copy_length { copy_length = new_length; }
                array_copy(ArrayBufferBytes, ArrayBufferBytes, next, 0, old, 0, copy_length);
                record.bytes = next;
            }
            return null;
        }
        fn ArrayBuffer_isView(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: anyref = first_argument_or_null(arguments);
            if ref_test!(value, Object) {
                let record: anyref = (value as Object).value;
                return new_boolean(ref_test!(record, DataViewRecord) || ref_test!(record, Uint8ArrayRecord));
            }
            return new_boolean(0);
        }

        fn DataView_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            if !is_new_target(meta) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("DataView requires new"))); }
            let buffer: anyref = first_argument_or_null(arguments);
            let record: ArrayBufferRecord = fs_arraybuffer_record(buffer);
            let offset: i32 = fs_binary_to_index(second_argument_or_null(arguments));
            if record.detached != 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer is detached"))); }
            let current: ArrayBufferBytes = record.bytes;
            let length: i32 = len!(current);
            if offset > length { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid DataView offset"))); }
            let view_length: i32 = length - offset;
            let tracking: i32 = record.resizable;
            if len!(arguments) > 2 {
                if !ref_test!(arguments[2], null) {
                    view_length = fs_binary_to_index(arguments[2]);
                    tracking = 0;
                    // Conversion can run user code that resizes the buffer.
                    current = record.bytes;
                    if record.detached != 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer is detached"))); }
                    length = len!(current);
                    if offset > length || view_length > length - offset { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid DataView length"))); }
                }
            }
            let result: Object = create_object();
            result.own_prototype = fs_binary_prototype(meta, global_dataview_prototype);
            result.value = DataViewRecord { buffer: buffer as Object, byte_offset: offset, byte_length: view_length, length_tracking: tracking | 8 };
            return result;
        }
        fn fs_dataview_length_for(view: DataViewRecord, buffer: ArrayBufferRecord, bytes: ArrayBufferBytes) -> i32 {
            if buffer.detached != 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer is detached"))); }
            let size: i32 = len!(bytes);
            if view.byte_offset > size { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("DataView is out of bounds"))); }
            if view.length_tracking & 1 != 0 { return size - view.byte_offset; }
            if view.byte_length > size - view.byte_offset { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("DataView is out of bounds"))); }
            return view.byte_length;
        }
        fn fs_dataview_length(view: DataViewRecord) -> i32 {
            let buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
            let bytes: ArrayBufferBytes = buffer.bytes;
            return fs_dataview_length_for(view, buffer, bytes);
        }
        fn DataView_buffer(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_dataview_record(this).buffer;
        }
        fn DataView_byteLength(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return new_number(fs_dataview_length(fs_dataview_record(this)) as f64);
        }
        fn DataView_byteOffset(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let view: DataViewRecord = fs_dataview_record(this);
            fs_dataview_length(view);
            return new_number(view.byte_offset as f64);
        }
        fn fs_dataview_get_byte(this: anyref, arguments: JSArgs) -> i32 {
            let view: DataViewRecord = fs_dataview_record(this);
            let index: i32 = fs_binary_to_index(first_argument_or_null(arguments));
            // Offset coercion can resize the backing buffer; fetch it only
            // afterwards, and use the same reference for bounds and the read.
            let buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
            let bytes: ArrayBufferBytes = buffer.bytes;
            if index >= fs_dataview_length_for(view, buffer, bytes) { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid DataView access"))); }
            return bytes[view.byte_offset + index] as i32;
        }
        fn DataView_getUint8(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return new_number(fs_dataview_get_byte(this, arguments) as f64);
        }
        fn DataView_getInt8(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: i32 = fs_dataview_get_byte(this, arguments);
            if value >= 128 { value = value - 256; }
            return new_number(value as f64);
        }
        fn DataView_setUint8(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let view: DataViewRecord = fs_dataview_record(this);
            let index: i32 = fs_binary_to_index(first_argument_or_null(arguments));
            let number: i32 = ToInt32(second_argument_or_null(arguments));
            // Value conversion may resize; retrieve storage after it completes.
            let buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
            let bytes: ArrayBufferBytes = buffer.bytes;
            if index >= fs_dataview_length_for(view, buffer, bytes) { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid DataView access"))); }
            bytes[view.byte_offset + index] = number;
            return null;
        }

        // Multi-byte integer operations work directly on the existing packed
        // guest bytes. They allocate no temporary byte arrays and obtain the
        // live backing storage only after all observable conversions.
        fn fs_dataview_get_integer(this: anyref, arguments: JSArgs, width: i32) -> i64 {
            let view: DataViewRecord = fs_dataview_record(this);
            let index: i32 = fs_binary_to_index(first_argument_or_null(arguments));
            let little: i32 = 0;
            if len!(arguments) > 1 { little = is_true(ToBoolean(arguments[1])); }
            let buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
            let bytes: ArrayBufferBytes = buffer.bytes;
            let available: i32 = fs_dataview_length_for(view, buffer, bytes);
            if index > available - width { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid DataView access"))); }
            let start: i32 = view.byte_offset + index;
            let result: i64 = 0 as i64;
            let i: i32 = 0;
            while i < width {
                let source: i32 = i;
                if little { source = width - i - 1; }
                result = (result << (8 as i64)) | ((bytes[start + source] as i32) as i64);
                i += 1;
            }
            return result;
        }
        fn fs_dataview_set_integer(this: anyref, arguments: JSArgs, width: i32) {
            let view: DataViewRecord = fs_dataview_record(this);
            let index: i32 = fs_binary_to_index(first_argument_or_null(arguments));
            let number: i32 = ToInt32(second_argument_or_null(arguments));
            let little: i32 = 0;
            if len!(arguments) > 2 { little = is_true(ToBoolean(arguments[2])); }
            fs_dataview_write_bits(view, index, width, little, number as i64);
        }
        fn fs_dataview_write_bits(view: DataViewRecord, index: i32, width: i32, little: i32, bits: i64) {
            let buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
            let bytes: ArrayBufferBytes = buffer.bytes;
            let available: i32 = fs_dataview_length_for(view, buffer, bytes);
            if index > available - width { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid DataView access"))); }
            let start: i32 = view.byte_offset + index;
            let i: i32 = 0;
            while i < width {
                let shift: i32 = (width - i - 1) * 8;
                if little { shift = i * 8; }
                bytes[start + i] = ((bits >> (shift as i64)) & (255 as i64)) as i32;
                i += 1;
            }
        }
        fn DataView_getUint16(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return new_number(fs_dataview_get_integer(this, arguments, 2) as f64);
        }
        fn DataView_getInt16(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: i64 = fs_dataview_get_integer(this, arguments, 2);
            if value >= (32768 as i64) { value = value - (65536 as i64); }
            return new_number(value as f64);
        }
        fn DataView_getUint32(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return new_number(fs_dataview_get_integer(this, arguments, 4) as f64);
        }
        fn DataView_getInt32(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: i32 = fs_dataview_get_integer(this, arguments, 4) as i32;
            return new_number(value as f64);
        }
        fn DataView_setInt16(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            fs_dataview_set_integer(this, arguments, 2);
            return null;
        }
        fn DataView_setInt32(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            fs_dataview_set_integer(this, arguments, 4);
            return null;
        }
        fn DataView_getFloat32(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let bits: i32 = fs_dataview_get_integer(this, arguments, 4) as i32;
            let value: f32 = f32_from_bits!(bits);
            return new_number(value as f64);
        }
        fn fs_dataview_float16_to_f64(bits: i32) -> f64 {
            let sign: i32 = (bits & 32768) << 16;
            let exponent: i32 = (bits >> 10) & 31;
            let fraction: i32 = bits & 1023;
            let output: i32 = sign;
            if exponent == 0 {
                if fraction == 0 { return f32_from_bits!(output) as f64; }
                let normalized: i32 = fraction;
                let unbiased: i32 = -14;
                while normalized < 1024 { normalized = normalized << 1; unbiased -= 1; }
                output = sign | ((unbiased + 127) << 23) | ((normalized & 1023) << 13);
            } else if exponent == 31 {
                output = sign | 2139095040 | (fraction << 13);
            } else {
                output = sign | ((exponent + 112) << 23) | (fraction << 13);
            }
            return f32_from_bits!(output) as f64;
        }
        fn DataView_getFloat16(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let bits: i32 = fs_dataview_get_integer(this, arguments, 2) as i32;
            return new_number(fs_dataview_float16_to_f64(bits));
        }
        fn DataView_getFloat64(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let bits: i64 = fs_dataview_get_integer(this, arguments, 8);
            return new_number(f64_from_bits!(bits));
        }
        fn DataView_setFloat32(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let view: DataViewRecord = fs_dataview_record(this);
            let index: i32 = fs_binary_to_index(first_argument_or_null(arguments));
            let value: f64 = ToNumber(second_argument_or_null(arguments)).value;
            let little: i32 = 0;
            if len!(arguments) > 2 { little = is_true(ToBoolean(arguments[2])); }
            let rounded: f32 = value as f32;
            let bits: i32 = f32_to_bits!(rounded);
            fs_dataview_write_bits(view, index, 4, little, bits as i64);
            return null;
        }
        fn fs_dataview_number_to_float16_bits(value: f64) -> i32 {
            let bits: i64 = f64_to_bits!(value);
            // Keep these as explicitly typed i64 locals. The wasm! parser
            // otherwise parses the unsuffixed literals as i32 before seeing
            // the surrounding bitwise expression, which overflows at macro
            // expansion time.
            let fraction_mask: i64 = 4503599627370495;
            let implicit_bit: i64 = 4503599627370496;
            let normal_remainder_mask: i64 = 4398046511103;
            let normal_halfway: i64 = 2199023255552;
            let sign: i32 = ((bits >> 48) & 32768) as i32;
            let exponent_bits: i32 = ((bits >> 52) & 2047) as i32;
            if exponent_bits == 2047 {
                if (bits & fraction_mask) != 0 { return 32256; }
                return sign | 31744;
            }
            if value == 0.0 { return sign; }
            if exponent_bits == 0 { return sign; }
            let exponent: i32 = exponent_bits - 1023;
            if exponent > 15 { return sign | 31744; }
            let mantissa: i64 = (bits & fraction_mask) | implicit_bit;
            if exponent >= -14 {
                let significand: i32 = (mantissa >> 42) as i32;
                let remainder: i64 = mantissa & normal_remainder_mask;
                let rounded: i32 = significand;
                if remainder > normal_halfway || (remainder == normal_halfway && (significand & 1) != 0) { rounded += 1; }
                if rounded == 2048 {
                    rounded = 1024;
                    exponent += 1;
                }
                if exponent > 15 { return sign | 31744; }
                return sign | ((exponent + 15) << 10) | (rounded - 1024);
            }
            if exponent < -25 { return sign; }
            let shift: i32 = 28 - exponent;
            let shift_wide: i64 = shift as i64;
            let significand: i32 = (mantissa >> shift_wide) as i32;
            let one: i64 = 1 as i64;
            let mask: i64 = (one << shift_wide) - one;
            let remainder: i64 = mantissa & mask;
            let halfway: i64 = one << (shift_wide - one);
            let rounded: i32 = significand;
            if remainder > halfway || (remainder == halfway && (significand & 1) != 0) { rounded += 1; }
            if rounded == 0 { return sign; }
            if rounded >= 1024 { return sign | 1024; }
            return sign | rounded;
        }
        fn DataView_setFloat16(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let view: DataViewRecord = fs_dataview_record(this);
            let index: i32 = fs_binary_to_index(first_argument_or_null(arguments));
            let value: f64 = ToNumber(second_argument_or_null(arguments)).value;
            let little: i32 = 0;
            if len!(arguments) > 2 { little = is_true(ToBoolean(arguments[2])); }
            fs_dataview_write_bits(view, index, 2, little, fs_dataview_number_to_float16_bits(value) as i64);
            return null;
        }
        fn DataView_setFloat64(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let view: DataViewRecord = fs_dataview_record(this);
            let index: i32 = fs_binary_to_index(first_argument_or_null(arguments));
            let value: f64 = ToNumber(second_argument_or_null(arguments)).value;
            let little: i32 = 0;
            if len!(arguments) > 2 { little = is_true(ToBoolean(arguments[2])); }
            let bits: i64 = f64_to_bits!(value);
            fs_dataview_write_bits(view, index, 8, little, bits);
            return null;
        }

        // BigInt limbs are little-endian base 2^24. Only the lowest three
        // limbs can contribute to the low 64 bits, independent of magnitude.
        fn fs_dataview_bigint_bits(value: anyref) -> i64 {
            let primitive: anyref = ToPrimitive(value, TO_PRIMITIVE_NUMBER);
            if is_boolean(primitive) { if is_true(primitive) { return 1 as i64; } return 0 as i64; }
            let bigint: Nullable<BigInt> = null;
            if ref_test!(primitive, BigInt) { bigint = primitive as BigInt; }
            else if ref_test!(primitive, String) || ref_test!(primitive, StaticString) { bigint = ToBigInt(primitive); }
            else { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot convert value to a BigInt"))); }
            let number: BigInt = bigint as BigInt;
            let digits: I32Array = number.digits;
            let count: i32 = len!(digits);
            let bits: i64 = 0 as i64;
            if count > 0 { bits = digits[0] as i64; }
            if count > 1 { bits = bits | ((digits[1] as i64) << (24 as i64)); }
            if count > 2 { bits = bits | ((digits[2] as i64) << (48 as i64)); }
            if number.negative != 0 { bits = (0 as i64) - bits; }
            return bits;
        }

        fn fs_bigint_from_64_bits(bits: i64, signed: i32) -> BigInt {
            if bits == (0 as i64) { return fs_zero_bigint; }
            let negative: i32 = 0;
            let magnitude: i64 = bits;
            if signed && bits < (0 as i64) {
                negative = 1;
                // Wasm integer subtraction wraps for the signed minimum.
                magnitude = (0 as i64) - bits;
            }
            let low: i32 = (magnitude & (0xffffff as i64)) as i32;
            let middle: i32 = ((magnitude >> (24 as i64)) & (0xffffff as i64)) as i32;
            let high: i32 = ((magnitude >> (48 as i64)) & (0xffff as i64)) as i32;
            let count: i32 = 1;
            if middle != 0 { count = 2; }
            if high != 0 { count = 3; }
            let digits: I32Array = [0; count];
            digits[0] = low;
            if count > 1 { digits[1] = middle; }
            if count > 2 { digits[2] = high; }
            return BigInt { negative: negative, digits: digits };
        }
        fn DataView_getBigInt64(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_bigint_from_64_bits(fs_dataview_get_integer(this, arguments, 8), 1);
        }
        fn DataView_getBigUint64(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_bigint_from_64_bits(fs_dataview_get_integer(this, arguments, 8), 0);
        }
        fn DataView_setBigInt64(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let view: DataViewRecord = fs_dataview_record(this);
            let index: i32 = fs_binary_to_index(first_argument_or_null(arguments));
            let bits: i64 = fs_dataview_bigint_bits(second_argument_or_null(arguments));
            let little: i32 = 0;
            if len!(arguments) > 2 { little = is_true(ToBoolean(arguments[2])); }
            fs_dataview_write_bits(view, index, 8, little, bits);
            return null;
        }

        fn fs_is_uint8array(value: anyref) -> i32 {
            if ref_test!(value, Object) {
                let record: anyref = (value as Object).value;
                if ref_test!(record, Uint8ArrayRecord) {
                    return ((record as Uint8ArrayRecord).length_tracking & 8) == 0;
                }
            }
            return 0;
        }
        fn fs_uint8array_record(value: anyref) -> Uint8ArrayRecord {
            if fs_is_uint8array(value) { return (value as Object).value as Uint8ArrayRecord; }
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray receiver required")));
        }
        fn fs_base64_matches_option(value: anyref, expected: StaticString) -> i32 {
            if !ref_test!(value, String) && !ref_test!(value, StaticString) { return 0; }
            let length: i32 = fs_regex_string_length(value);
            if length != expected.length { return 0; }
            let i: i32 = 0;
            while i < length {
                if fs_regex_string_code(value, i) != memory::<u16>[expected.offset + i * 2] { return 0; }
                i += 1;
            }
            return 1;
        }
        fn fs_base64_ascii_whitespace(code: i32) -> i32 {
            return code == 9 || code == 10 || code == 12 || code == 13 || code == 32;
        }
        fn fs_base64_skip_whitespace(text: anyref, index: i32, length: i32) -> i32 {
            let mut cursor: i32 = index;
            while cursor < length {
                if !fs_base64_ascii_whitespace(fs_regex_string_code(text, cursor)) { break; }
                cursor += 1;
            }
            return cursor;
        }
        // Return a sextet or -1. The alphabets intentionally reject the other
        // alphabet's punctuation instead of accepting a mixed alphabet.
        fn fs_base64_sextet(code: i32, alphabet: i32) -> i32 {
            if code >= 65 && code <= 90 { return code - 65; }
            if code >= 97 && code <= 122 { return code - 97 + 26; }
            if code >= 48 && code <= 57 { return code - 48 + 52; }
            if code == 43 && alphabet == 0 { return 62; }
            if code == 47 && alphabet == 0 { return 63; }
            if code == 45 && alphabet == 1 { return 62; }
            if code == 95 && alphabet == 1 { return 63; }
            return -1;
        }
        fn fs_base64_decode(text: anyref, alphabet: i32, handling: i32, max_length: i32) -> Base64DecodeResult {
            let length: i32 = fs_regex_string_length(text);
            // At most floor(3n/4) bytes can be decoded from n code units.
            // Split the arithmetic to avoid overflowing for large strings.
            let mut capacity: i32 = (length / 4) * 3 + ((length % 4) * 3) / 4;
            if capacity > max_length { capacity = max_length; }
            let mut bytes: ArrayBufferBytes = fs_empty_binary_bytes;
            if capacity > 0 { bytes = [0; capacity]; }
            let result: Base64DecodeResult = Base64DecodeResult { read: 0, written: 0, bytes: bytes, error: 0 };
            // FromBase64 returns before inspecting input when the target is
            // full. This also avoids temporary allocation for zero capacity.
            if max_length == 0 { return result; }

            let mut index: i32 = 0;
            let mut chunk_length: i32 = 0;
            let mut q0: i32 = 0;
            let mut q1: i32 = 0;
            let mut q2: i32 = 0;
            let mut q3: i32 = 0;
            while index < length {
                index = fs_base64_skip_whitespace(text, index, length);
                if index == length { break; }

                let code: i32 = fs_regex_string_code(text, index);
                index += 1;
                if code == 61 {
                    if chunk_length < 2 { result.error = 1; return result; }
                    index = fs_base64_skip_whitespace(text, index, length);
                    if chunk_length == 2 {
                        if index == length {
                            if handling == 2 { return result; }
                            result.error = 1;
                            return result;
                        }
                        if fs_regex_string_code(text, index) == 61 {
                            index += 1;
                            index = fs_base64_skip_whitespace(text, index, length);
                        }
                    }
                    if index < length { result.error = 1; return result; }
                    if chunk_length == 2 {
                        if handling == 1 && (q1 & 15) != 0 { result.error = 1; return result; }
                        bytes[result.written] = (q0 << 2) | (q1 >> 4);
                        result.written = result.written + 1;
                    } else {
                        if handling == 1 && (q2 & 3) != 0 { result.error = 1; return result; }
                        bytes[result.written] = (q0 << 2) | (q1 >> 4);
                        bytes[result.written + 1] = ((q1 & 15) << 4) | (q2 >> 2);
                        result.written = result.written + 2;
                    }
                    result.read = length;
                    return result;
                }

                let sextet: i32 = fs_base64_sextet(code, alphabet);
                if sextet < 0 { result.error = 1; return result; }
                if (max_length - result.written == 1 && chunk_length == 2) ||
                    (max_length - result.written == 2 && chunk_length == 3) {
                    return result;
                }
                if chunk_length == 0 { q0 = sextet; }
                else if chunk_length == 1 { q1 = sextet; }
                else if chunk_length == 2 { q2 = sextet; }
                else { q3 = sextet; }
                chunk_length += 1;
                if chunk_length == 4 {
                    bytes[result.written] = (q0 << 2) | (q1 >> 4);
                    bytes[result.written + 1] = ((q1 & 15) << 4) | (q2 >> 2);
                    bytes[result.written + 2] = ((q2 & 3) << 6) | q3;
                    result.written = result.written + 3;
                    result.read = index;
                    chunk_length = 0;
                    if result.written == max_length { return result; }
                }
            }
            if chunk_length > 0 {
                if handling == 2 { return result; }
                if handling == 1 || chunk_length == 1 {
                    result.error = 1;
                    return result;
                }
                if chunk_length == 2 {
                    bytes[result.written] = (q0 << 2) | (q1 >> 4);
                    result.written = result.written + 1;
                } else {
                    bytes[result.written] = (q0 << 2) | (q1 >> 4);
                    bytes[result.written + 1] = ((q1 & 15) << 4) | (q2 >> 2);
                    result.written = result.written + 2;
                }
            }
            result.read = length;
            return result;
        }
        fn Uint8Array_setFromBase64(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: Uint8ArrayRecord = fs_uint8array_record(this);
            if (target.length_tracking & 1022 != 0) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Uint8Array receiver required")));
            }
            let text: anyref = first_argument_or_null(arguments);
            if !ref_test!(text, String) && !ref_test!(text, StaticString) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Base64 input must be a string")));
            }
            let options: anyref = second_argument_or_null(arguments);
            if !ref_test!(options, null) && !is_object(options) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Base64 options must be an object")));
            }
            let mut alphabet_value: anyref = null;
            if !ref_test!(options, null) { alphabet_value = get_property_value(options, data!("alphabet")); }
            let mut alphabet: i32 = 0;
            if !ref_test!(alphabet_value, null) {
                if fs_base64_matches_option(alphabet_value, new_static_string(data!("base64"), 6)) { alphabet = 0; }
                else if fs_base64_matches_option(alphabet_value, new_static_string(data!("base64url"), 9)) { alphabet = 1; }
                else { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid base64 alphabet"))); }
            }
            let mut handling_value: anyref = null;
            if !ref_test!(options, null) { handling_value = get_property_value(options, data!("lastChunkHandling")); }
            let mut handling: i32 = 0;
            if !ref_test!(handling_value, null) {
                if fs_base64_matches_option(handling_value, new_static_string(data!("loose"), 5)) { handling = 0; }
                else if fs_base64_matches_option(handling_value, new_static_string(data!("strict"), 6)) { handling = 1; }
                else if fs_base64_matches_option(handling_value, new_static_string(data!("stop-before-partial"), 19)) { handling = 2; }
                else { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid lastChunkHandling"))); }
            }
            let length: i32 = fs_uint8array_length(target);
            if length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Uint8Array is detached or out of bounds"))); }
            let decoded: Base64DecodeResult = fs_base64_decode(text, alphabet, handling, length);
            let buffer: ArrayBufferRecord = fs_arraybuffer_record(target.buffer);
            let target_bytes: ArrayBufferBytes = buffer.bytes;
            if decoded.written != 0 {
                array_copy(ArrayBufferBytes, ArrayBufferBytes, target_bytes, target.byte_offset, decoded.bytes, 0, decoded.written);
            }
            if decoded.error != 0 { throw!(JSException, create_error(data!("SyntaxError"), create_string_from_array("Invalid base64 input"))); }
            let result: Object = create_object();
            set_property(result, data!("read"), create_property(new_number(decoded.read as f64)));
            set_property(result, data!("written"), create_property(new_number(decoded.written as f64)));
            return result;
        }
        // The view record remains shared by integer typed-array constructors.
        // Bits 4-7 encode element width and floating-point formats; low bits
        // retain tracking, signedness, clamped-byte behavior, and DataView kind.
        fn fs_uint8array_element_size(view: Uint8ArrayRecord) -> i32 {
            if view.length_tracking & 768 != 0 { return 8; }
            if view.length_tracking & 128 != 0 { return 8; }
            if view.length_tracking & 64 != 0 { return 4; }
            if view.length_tracking & 32 != 0 { return 4; }
            if view.length_tracking & 16 != 0 { return 2; }
            return 1;
        }
        fn fs_typedarray_element_size(kind: i32) -> i32 {
            if kind & 768 != 0 { return 8; }
            if kind & 128 != 0 { return 8; }
            if kind & 64 != 0 { return 4; }
            if kind & 32 != 0 { return 4; }
            if kind & 16 != 0 { return 2; }
            return 1;
        }
        // Returns -1 when the view is out of bounds. Tracking views become
        // valid again if the resizable buffer grows back.
        fn fs_uint8array_length_for(view: Uint8ArrayRecord, buffer: ArrayBufferRecord, bytes: ArrayBufferBytes) -> i32 {
            if buffer.detached != 0 { return -1; }
            let size: i32 = len!(bytes);
            if view.byte_offset > size { return -1; }
            let element_size: i32 = fs_uint8array_element_size(view);
            if view.length_tracking & 1 != 0 { return (size - view.byte_offset) / element_size; }
            if view.byte_length > size - view.byte_offset { return -1; }
            return view.byte_length / element_size;
        }
        fn fs_uint8array_length(view: Uint8ArrayRecord) -> i32 {
            let buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
            let bytes: ArrayBufferBytes = buffer.bytes;
            return fs_uint8array_length_for(view, buffer, bytes);
        }
        fn fs_uint8array_valid_index(view: Uint8ArrayRecord, index: i64) -> i32 {
            if index < (0 as i64) || index >= (2147483647 as i64) { return 0; }
            return index < (fs_uint8array_length(view) as i64);
        }
        // Non-negative integers return their index, -2 denotes another
        // canonical numeric index (such as -0 or 1.5), and -1 denotes an
        // ordinary property. Normal names avoid numeric conversion entirely.
        fn fs_uint8array_index_key(key: String) -> i64 {
            let index: i64 = fs_array_index_key(key);
            if index >= (0 as i64) { return index; }
            if key.length == 0 { return -1 as i64; }
            let data: I32Array = key.data;
            if key.length == 2 { if data[0] == 45 && data[1] == 48 { return -2 as i64; } }
            // Decimal formatting never emits redundant leading zeroes, radix
            // prefixes, or exponent notation for zero. These are ordinary keys
            // and do not need number boxes, scratch or host formatting.
            if key.length > 1 && data[0] == 48 {
                let second: i32 = data[1];
                if (second >= 48 && second <= 57) || second == 120 || second == 88 || second == 111 || second == 79 || second == 98 || second == 66 || second == 101 || second == 69 { return -1 as i64; }
            }
            if key.length > 2 {
                if data[0] == 45 && data[1] == 48 {
                    let third: i32 = data[2];
                    if (third >= 48 && third <= 57) || third == 120 || third == 88 || third == 111 || third == 79 || third == 98 || third == 66 || third == 101 || third == 69 { return -1 as i64; }
                }
            }
            let first: i32 = data[0];
            if (first < 48 || first > 57) && first != 45 && first != 46 && first != 78 && first != 73 { return -1 as i64; }
            let offset: i32 = get_data_offset_str(data);
            if offset == data!("NaN") || offset == data!("Infinity") || offset == data!("-Infinity") { return -2 as i64; }
            let number: Number = StringToNumber(key);
            let canonical: String = NumberToString(number, 10);
            if are_strings_eq(key, canonical) { return -2 as i64; }
            return -1 as i64;
        }
        // Decode an already range-checked element from a single backing-byte
        // snapshot. Callers own bounds validation and supply its byte offset.
        fn fs_uint8array_decode_at(view: Uint8ArrayRecord, bytes: ArrayBufferBytes, offset: i32, element_size: i32) -> i64 {
            let value: i64 = ((bytes[offset] as i32) & 255) as i64;
            if element_size >= 2 { value = value | ((((bytes[offset + 1] as i32) & 255) as i64) << (8 as i64)); }
            if element_size >= 4 {
                value = value | ((((bytes[offset + 2] as i32) & 255) as i64) << (16 as i64));
                value = value | ((((bytes[offset + 3] as i32) & 255) as i64) << (24 as i64));
            }
            if view.length_tracking & 2 != 0 {
                let sign_bit: i64 = 128 as i64;
                let modulus: i64 = 256 as i64;
                if element_size == 2 { sign_bit = 32768 as i64; modulus = 65536 as i64; }
                if element_size == 4 { sign_bit = 2147483648 as i64; modulus = 4294967296 as i64; }
                if value >= sign_bit { value = value - modulus; }
            }
            return value;
        }
        fn fs_uint8array_get_index(view: Uint8ArrayRecord, index: f64) -> anyref {
            if index < 0.0 || index >= 2147483647.0 || index != floor!(index) { return null; }
            let buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
            let bytes: ArrayBufferBytes = buffer.bytes;
            let length: i32 = fs_uint8array_length_for(view, buffer, bytes);
            if index >= length as f64 { return null; }
            let element_size: i32 = fs_uint8array_element_size(view);
            let offset: i32 = view.byte_offset + (index as i32) * element_size;
            return fs_typedarray_read_value(view, bytes, offset, element_size);
        }
        fn fs_typedarray_read_number(view: Uint8ArrayRecord, bytes: ArrayBufferBytes, offset: i32, element_size: i32) -> f64 {
            if view.length_tracking & 64 != 0 {
                let bits: i32 = fs_uint8array_decode_at(view, bytes, offset, element_size) as i32;
                return f32_from_bits!(bits) as f64;
            }
            if view.length_tracking & 128 != 0 {
                // Backing bytes are little-endian; reverse the assembled big-endian word.
                let reversed: i64 = 0 as i64;
                let j: i32 = 0;
                while j < 8 { reversed = (reversed << (8 as i64)) | ((((bytes[offset + 7 - j] as i32) & 255) as i64)); j += 1; }
                return f64_from_bits!(reversed);
            }
            return fs_uint8array_decode_at(view, bytes, offset, element_size) as f64;
        }
        fn fs_typedarray_read_bigint_bits(bytes: ArrayBufferBytes, offset: i32) -> i64 {
            let bits: i64 = 0 as i64;
            let i: i32 = 0;
            while i < 8 { bits = bits | ((((bytes[offset + i] as i32) & 255) as i64) << ((i * 8) as i64)); i += 1; }
            return bits;
        }
        fn fs_typedarray_read_value(view: Uint8ArrayRecord, bytes: ArrayBufferBytes, offset: i32, element_size: i32) -> anyref {
            if view.length_tracking & 768 != 0 { return fs_bigint_from_64_bits(fs_typedarray_read_bigint_bits(bytes, offset), view.length_tracking & 2 != 0); }
            return new_number(fs_typedarray_read_number(view, bytes, offset, element_size));
        }
        fn fs_bytearray_convert(value: anyref, kind: i32) -> i32 {
            if kind & 4 == 0 { return ToInt32(value); }
            // ToUint8Clamp: NaN and negative values become zero, and exact
            // halfway values round to the even integer.
            let number: f64 = ToNumber(value).value;
            if number != number || number <= 0.0 { return 0; }
            if number >= 255.0 { return 255; }
            let lower: f64 = floor!(number);
            let result: i32 = lower as i32;
            let fraction: f64 = number - lower;
            if fraction > 0.5 || (fraction == 0.5 && result & 1 != 0) { result += 1; }
            return result;
        }
        fn fs_typedarray_byte_length(element_count: i32, element_size: i32) -> i32 {
            if element_count < 0 || element_count > 2147483647 / element_size {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("TypedArray too large")));
            }
            return element_count * element_size;
        }
        fn fs_typedarray_write_value(bytes: ArrayBufferBytes, offset: i32, kind: i32, value: anyref) {
            if kind & 768 != 0 {
                let bigint_bits: i64 = fs_dataview_bigint_bits(value);
                let bigint_byte: i32 = 0;
                while bigint_byte < 8 { bytes[offset + bigint_byte] = ((bigint_bits >> ((bigint_byte * 8) as i64)) & (255 as i64)) as i32; bigint_byte += 1; }
                return;
            }
            if kind & 64 != 0 {
                let number: f64 = ToNumber(value).value;
                let bits: i32 = f32_to_bits!(number as f32);
                fs_typedarray_store_integer(bytes, offset, 64, bits as i64);
                return;
            }
            if kind & 128 != 0 {
                let number64: f64 = ToNumber(value).value;
                let bits64: i64 = f64_to_bits!(number64);
                let i: i32 = 0;
                while i < 8 { bytes[offset + i] = ((bits64 >> ((i * 8) as i64)) & (255 as i64)) as i32; i += 1; }
                return;
            }
            let converted: i32 = fs_bytearray_convert(value, kind);
            fs_typedarray_store_integer(bytes, offset, kind, converted as i64);
        }
        fn fs_typedarray_write_bigint_bits(bytes: ArrayBufferBytes, offset: i32, bigint_bits: i64) {
            let bigint_byte: i32 = 0;
            while bigint_byte < 8 { bytes[offset + bigint_byte] = ((bigint_bits >> ((bigint_byte * 8) as i64)) & (255 as i64)) as i32; bigint_byte += 1; }
        }
        fn fs_typedarray_convert_integer(value: i64, kind: i32) -> i64 {
            if kind & 4 != 0 {
                if value <= (0 as i64) { return 0 as i64; }
                if value >= (255 as i64) { return 255 as i64; }
            }
            return value;
        }
        fn fs_typedarray_write_integer(bytes: ArrayBufferBytes, offset: i32, kind: i32, value: i64) {
            let converted: i64 = fs_typedarray_convert_integer(value, kind);
            fs_typedarray_store_integer(bytes, offset, kind, converted);
        }
        fn fs_typedarray_write_number(bytes: ArrayBufferBytes, offset: i32, kind: i32, value: f64) {
            if kind & 64 != 0 {
                let bits: i32 = f32_to_bits!(value as f32);
                fs_typedarray_store_integer(bytes, offset, 64, bits as i64);
                return;
            }
            if kind & 128 != 0 {
                let bits64: i64 = f64_to_bits!(value);
                let i: i32 = 0;
                while i < 8 { bytes[offset + i] = ((bits64 >> ((i * 8) as i64)) & (255 as i64)) as i32; i += 1; }
                return;
            }
            let converted: i64 = 0 as i64;
            if kind & 4 != 0 {
                if value != value || value <= 0.0 { converted = 0 as i64; }
                else if value >= 255.0 { converted = 255 as i64; }
                else {
                    let lower: f64 = floor!(value);
                    converted = lower as i64;
                    let fraction: f64 = value - lower;
                    if fraction > 0.5 || (fraction == 0.5 && converted & 1 != 0) { converted += 1; }
                }
            } else {
                // Match ToInt32's modulo behavior without allocating a Number
                // wrapper for every element in a cross-type typed-array copy.
                if (value >= -9223372036854775808.0) && (value < 9223372036854775808.0) { converted = value as i64; }
                else if (value > -19342813113834066795298816.0) && (value < 19342813113834066795298816.0) {
                    let quotient: f64 = value / 4294967296.0;
                    let reduced: f64 = value - trunc!(quotient) * 4294967296.0;
                    converted = reduced as i64;
                }
            }
            fs_typedarray_store_integer(bytes, offset, kind, converted);
        }
        fn fs_typedarray_store_integer(bytes: ArrayBufferBytes, offset: i32, kind: i32, converted: i64) {
            bytes[offset] = (converted & (255 as i64)) as i32;
            if kind & 16 != 0 || kind & 32 != 0 || kind & 64 != 0 { bytes[offset + 1] = ((converted >> (8 as i64)) & (255 as i64)) as i32; }
            if kind & 32 != 0 || kind & 64 != 0 {
                bytes[offset + 2] = ((converted >> (16 as i64)) & (255 as i64)) as i32;
                bytes[offset + 3] = ((converted >> (24 as i64)) & (255 as i64)) as i32;
            }
        }
        fn fs_uint8array_set_index(view: Uint8ArrayRecord, index: f64, value: anyref) {
            // IntegerIndexedElementSet converts even an out-of-range value;
            // that conversion may resize the backing buffer.
            if view.length_tracking & 768 != 0 {
                let bigint_bits: i64 = fs_dataview_bigint_bits(value);
                if index < 0.0 || index >= 2147483647.0 || index != floor!(index) { return; }
                let bigint_buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
                let bigint_bytes: ArrayBufferBytes = bigint_buffer.bytes;
                let bigint_length: i32 = fs_uint8array_length_for(view, bigint_buffer, bigint_bytes);
                if index < bigint_length as f64 {
                    let bigint_offset: i32 = view.byte_offset + (index as i32) * 8;
                    let bigint_byte: i32 = 0;
                    while bigint_byte < 8 { bigint_bytes[bigint_offset + bigint_byte] = ((bigint_bits >> ((bigint_byte * 8) as i64)) & (255 as i64)) as i32; bigint_byte += 1; }
                }
                return;
            }
            if view.length_tracking & 192 != 0 {
                let number: f64 = ToNumber(value).value;
                if index < 0.0 || index >= 2147483647.0 || index != floor!(index) { return; }
                let float_buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
                let float_bytes: ArrayBufferBytes = float_buffer.bytes;
                let float_length: i32 = fs_uint8array_length_for(view, float_buffer, float_bytes);
                if index < float_length as f64 { fs_typedarray_write_number(float_bytes, view.byte_offset + (index as i32) * fs_uint8array_element_size(view), view.length_tracking, number); }
                return;
            }
            let converted: i32 = fs_bytearray_convert(value, view.length_tracking);
            if index < 0.0 || index >= 2147483647.0 || index != floor!(index) { return; }
            let buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
            let bytes: ArrayBufferBytes = buffer.bytes;
            let length: i32 = fs_uint8array_length_for(view, buffer, bytes);
            if index < length as f64 {
                let element_size: i32 = fs_uint8array_element_size(view);
                let offset: i32 = view.byte_offset + (index as i32) * element_size;
                fs_typedarray_store_integer(bytes, offset, view.length_tracking, converted as i64);
            }
        }
        fn fs_typedarray_set_from_typedarray(target: Uint8ArrayRecord, target_offset: Number, source: Uint8ArrayRecord) {
            let target_buffer: ArrayBufferRecord = fs_arraybuffer_record(target.buffer);
            let target_bytes: ArrayBufferBytes = target_buffer.bytes;
            let target_length: i32 = fs_uint8array_length_for(target, target_buffer, target_bytes);
            if target_length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }
            let source_buffer: ArrayBufferRecord = fs_arraybuffer_record(source.buffer);
            let source_bytes: ArrayBufferBytes = source_buffer.bytes;
            let source_length: i32 = fs_uint8array_length_for(source, source_buffer, source_bytes);
            if source_length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }
            if is_infinity(target_offset) { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid TypedArray offset"))); }
            if target_offset.value + (source_length as f64) > target_length as f64 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Source is too large")));
            }
            let target_is_bigint: i32 = target.length_tracking & 768 != 0;
            let source_is_bigint: i32 = source.length_tracking & 768 != 0;
            if target_is_bigint != source_is_bigint { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot mix BigInt and other types"))); }

            let target_element_size: i32 = fs_uint8array_element_size(target);
            let source_element_size: i32 = fs_uint8array_element_size(source);
            let source_byte_length: i32 = source_length * source_element_size;
            let source_start: i32 = source.byte_offset;
            let target_start: i32 = target.byte_offset + (target_offset.value as i32) * target_element_size;
            let same_type: i32 = (target.length_tracking & 1014) == (source.length_tracking & 1014);
            // BigInt64 and BigUint64 differ only in interpretation: their
            // modulo-2^64 byte representation is identical for typed-array set.
            if same_type || target_is_bigint {
                if source_byte_length != 0 {
                    array_copy(ArrayBufferBytes, ArrayBufferBytes, target_bytes, target_start, source_bytes, source_start, source_byte_length);
                }
                return;
            }

            let copy_source: ArrayBufferBytes = source_bytes;
            let copy_source_offset: i32 = source_start;
            let ranges_overlap: i32 = target.buffer == source.buffer &&
                target_start < source_start + source_byte_length &&
                source_start < target_start + source_length * target_element_size;
            if ranges_overlap && source_byte_length != 0 {
                let snapshot: ArrayBufferBytes = [0; source_byte_length];
                array_copy(ArrayBufferBytes, ArrayBufferBytes, snapshot, 0, source_bytes, source_start, source_byte_length);
                copy_source = snapshot;
                copy_source_offset = 0;
            }
            let index: i32 = 0;
            while index < source_length {
                let source_offset: i32 = copy_source_offset + index * source_element_size;
                let target_offset_bytes: i32 = target_start + index * target_element_size;
                let number: f64 = fs_typedarray_read_number(source, copy_source, source_offset, source_element_size);
                fs_typedarray_write_number(target_bytes, target_offset_bytes, target.length_tracking, number);
                index += 1;
            }
        }
        fn fs_typedarray_set_from_arraylike(target: Uint8ArrayRecord, target_offset: Number, source: anyref) {
            let target_buffer: ArrayBufferRecord = fs_arraybuffer_record(target.buffer);
            let target_bytes: ArrayBufferBytes = target_buffer.bytes;
            let target_length: i32 = fs_uint8array_length_for(target, target_buffer, target_bytes);
            if target_length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }
            let source_object: anyref = ToObject(source);
            let source_length: Number = LengthOfArrayLike(source_object);
            if is_infinity(target_offset) { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid TypedArray offset"))); }
            if target_offset.value + source_length.value > target_length as f64 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Source is too large")));
            }
            let index: i32 = 0;
            let count: i32 = source_length.value as i32;
            while index < count {
                let value: anyref = fs_apply_get_index(source_object, index);
                fs_uint8array_set_index(target, target_offset.value + (index as f64), value);
                index += 1;
            }
        }
        fn TypedArray_set(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: Uint8ArrayRecord = fs_uint8array_record(this);
            let target_offset: Number = ToIntegerOrInfinity(second_argument_or_null(arguments));
            if target_offset.value < 0.0 { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid TypedArray offset"))); }
            let source: anyref = first_argument_or_null(arguments);
            if fs_is_uint8array(source) {
                fs_typedarray_set_from_typedarray(target, target_offset, fs_uint8array_record(source));
            } else {
                fs_typedarray_set_from_arraylike(target, target_offset, source);
            }
            return null;
        }
        fn fs_uint8array_new_buffer(length: i32) -> Object {
            let bytes: ArrayBufferBytes = fs_empty_binary_bytes;
            if length != 0 { bytes = [0; length]; }
            let buffer: Object = create_object();
            buffer.own_prototype = global_arraybuffer_prototype;
            buffer.value = ArrayBufferRecord { bytes: bytes, max_byte_length: length, resizable: 0, detached: 0 };
            return buffer;
        }
        fn fs_uint8array_wrap(buffer: Object, offset: i32, length: i32, tracking: i32, prototype: anyref) -> Object {
            let result: Object = create_object();
            result.own_prototype = prototype;
            result.value = Uint8ArrayRecord { buffer: buffer, byte_offset: offset, byte_length: length, length_tracking: tracking };
            return result;
        }
        fn fs_uint8array_from_object(source: anyref, prototype: anyref, kind: i32) -> Object {
            let method: anyref = get_property_value_sym(source, symbol_iterator as Symbol);
            let values: AnyrefArray = fs_empty_array_elements;
            let count: i32 = 0;
            let iterable: i32 = !is_null_or_undefined(method);
            if iterable {
                if !ref_test!(method, Function) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Iterator is not callable"))); }
                let iterator: anyref = call_function(method as Function, source, create_arguments_0(), null);
                if !is_object(iterator) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid iterator"))); }
                let next: anyref = get_property_value(iterator, data!("next"));
                if !ref_test!(next, Function) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid iterator next"))); }
                let done: i32 = 0;
                while !done {
                    let step: anyref = call_function(next as Function, iterator, create_arguments_0(), null);
                    if !is_object(step) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid iterator result"))); }
                    done = is_true(ToBoolean(get_property_value(step, data!("done"))));
                    if !done {
                        let value: anyref = get_property_value(step, data!("value"));
                        if count == len!(values) {
                            let old_size: i32 = len!(values);
                            let capacity: i32 = 4;
                            if old_size > 0 {
                                if old_size > 1073741823 { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Uint8Array too large"))); }
                                capacity = old_size * 2;
                            }
                            let next_values: AnyrefArray = [null; capacity];
                            if count != 0 { array_copy(AnyrefArray, AnyrefArray, next_values, 0, values, 0, count); }
                            values = next_values;
                        }
                        values[count] = value;
                        count += 1;
                    }
                }
            } else {
                let length_value: Number = ToIntegerOrInfinity(get_property_value(source, data!("length")));
                if length_value.value > 2147483647.0 || is_infinity(length_value) {
                    if length_value.value > 0.0 { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Uint8Array too large"))); }
                } else if length_value.value > 0.0 { count = length_value.value as i32; }
            }
            let element_size: i32 = fs_typedarray_element_size(kind);
            let byte_length: i32 = fs_typedarray_byte_length(count, element_size);
            let buffer: Object = fs_uint8array_new_buffer(byte_length);
            let bytes: ArrayBufferBytes = fs_arraybuffer_record(buffer).bytes;
            let view: Object = fs_uint8array_wrap(buffer, 0, byte_length, kind, prototype);
            let i: i32 = 0;
            while i < count {
                let value: anyref = null;
                if iterable { value = values[i]; }
                else { value = fs_apply_get_index(source, i); }
                fs_typedarray_write_value(bytes, i * element_size, kind, value);
                i += 1;
            }
            return view;
        }
        fn fs_bytearray_constructor(arguments: JSArgs, meta: anyref, kind: i32) -> anyref {
            if !is_new_target(meta) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray requires new"))); }
            let source: anyref = first_argument_or_null(arguments);
            let fallback: anyref = global_uint8array_prototype;
            if kind == 2 { fallback = global_int8array_prototype; }
            if kind == 4 { fallback = global_uint8clampedarray_prototype; }
            if kind == 16 { fallback = global_uint16array_prototype; }
            if kind == 18 { fallback = global_int16array_prototype; }
            if kind == 32 { fallback = global_uint32array_prototype; }
            if kind == 34 { fallback = global_int32array_prototype; }
            if kind == 64 { fallback = global_float32array_prototype; }
            if kind == 128 { fallback = global_float64array_prototype; }
            if kind == 258 { fallback = global_bigint64array_prototype; }
            if kind == 512 { fallback = global_biguint64array_prototype; }
            let element_size: i32 = fs_typedarray_element_size(kind);
            // Primitive length coercion precedes prototype lookup; object
            // initialization obtains the prototype before observable hooks.
            if !is_object(source) {
                let count: i32 = fs_binary_to_index(source);
                let byte_length: i32 = fs_typedarray_byte_length(count, element_size);
                let prototype: anyref = fs_binary_prototype(meta, fallback);
                return fs_uint8array_wrap(fs_uint8array_new_buffer(byte_length), 0, byte_length, kind, prototype);
            }
            let prototype: anyref = fs_binary_prototype(meta, fallback);
            if fs_is_uint8array(source) {
                let source_view: Uint8ArrayRecord = fs_uint8array_record(source);
                let source_buffer: ArrayBufferRecord = fs_arraybuffer_record(source_view.buffer);
                let source_bytes: ArrayBufferBytes = source_buffer.bytes;
                let count: i32 = fs_uint8array_length_for(source_view, source_buffer, source_bytes);
                if count < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Uint8Array is out of bounds"))); }
                let source_is_bigint: i32 = source_view.length_tracking & 768 != 0;
                let target_is_bigint: i32 = kind & 768 != 0;
                let byte_length: i32 = fs_typedarray_byte_length(count, element_size);
                let buffer: Object = fs_uint8array_new_buffer(byte_length);
                let bytes: ArrayBufferBytes = fs_arraybuffer_record(buffer).bytes;
                // The specification allocates the target buffer before
                // rejecting typed arrays with different content types.
                if source_is_bigint != target_is_bigint { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot mix BigInt and other types"))); }
                if source_is_bigint || (source_view.length_tracking & 1014) == (kind & 1014) {
                    if byte_length != 0 { array_copy(ArrayBufferBytes, ArrayBufferBytes, bytes, 0, source_bytes, source_view.byte_offset, byte_length); }
                } else {
                    let source_element_size: i32 = fs_uint8array_element_size(source_view);
                    let i: i32 = 0;
                    while i < count {
                        let source_offset: i32 = source_view.byte_offset + i * source_element_size;
                        let value: f64 = fs_typedarray_read_number(source_view, source_bytes, source_offset, source_element_size);
                        fs_typedarray_write_number(bytes, i * element_size, kind, value);
                        i += 1;
                    }
                }
                return fs_uint8array_wrap(buffer, 0, byte_length, kind, prototype);
            }
            if ref_test!(source, Object) {
                if ref_test!((source as Object).value, ArrayBufferRecord) {
                    let record: ArrayBufferRecord = fs_arraybuffer_record(source);
                    let offset: i32 = fs_binary_to_index(second_argument_or_null(arguments));
                    let alignment_mask: i32 = element_size - 1;
                    if offset & alignment_mask != 0 { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid TypedArray offset"))); }
                    let explicit: i32 = 0;
                    let count: i32 = 0;
                    if len!(arguments) > 2 {
                        if !ref_test!(arguments[2], null) { explicit = 1; count = fs_binary_to_index(arguments[2]); }
                    }
                    let byte_length: i32 = 0;
                    if explicit { byte_length = fs_typedarray_byte_length(count, element_size); }
                    // Both coercions can resize the buffer, so obtain bytes after
                    // both conversions and validate against the same snapshot.
                    if record.detached != 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("ArrayBuffer is detached"))); }
                    let bytes: ArrayBufferBytes = record.bytes;
                    let size: i32 = len!(bytes);
                    if offset > size { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid TypedArray offset"))); }
                    if explicit && byte_length > size - offset { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid TypedArray length"))); }
                    let tracking: i32 = 0;
                    if !explicit {
                        byte_length = size - offset;
                        tracking = record.resizable;
                        if tracking == 0 && byte_length & alignment_mask != 0 {
                            throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid TypedArray length")));
                        }
                    }
                    return fs_uint8array_wrap(source as Object, offset, byte_length, tracking | (kind), prototype);
                }
            }
            return fs_uint8array_from_object(source, prototype, kind);
        }
        fn Uint8Array_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_bytearray_constructor(arguments, meta, 0);
        }
        fn Int8Array_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_bytearray_constructor(arguments, meta, 2);
        }
        fn Uint16Array_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_bytearray_constructor(arguments, meta, 16);
        }
        fn Int16Array_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_bytearray_constructor(arguments, meta, 18);
        }
        fn Uint32Array_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_bytearray_constructor(arguments, meta, 32);
        }
        fn Int32Array_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_bytearray_constructor(arguments, meta, 34);
        }
        fn Float32Array_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { return fs_bytearray_constructor(arguments, meta, 64); }
        fn Float64Array_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { return fs_bytearray_constructor(arguments, meta, 128); }
        fn BigInt64Array_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { return fs_bytearray_constructor(arguments, meta, 258); }
        fn BigUint64Array_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { return fs_bytearray_constructor(arguments, meta, 512); }
        fn Uint8ClampedArray_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_bytearray_constructor(arguments, meta, 4);
        }
        fn TypedArray_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is abstract")));
        }
        fn TypedArray_species(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return this;
        }
        fn TypedArray_buffer(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_uint8array_record(this).buffer;
        }
        fn TypedArray_length(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let length: i32 = fs_uint8array_length(fs_uint8array_record(this));
            if length < 0 { length = 0; }
            return new_number(length as f64);
        }
        fn TypedArray_byteLength(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let view: Uint8ArrayRecord = fs_uint8array_record(this);
            let length: i32 = fs_uint8array_length(view);
            if length < 0 { return new_number(0); }
            return new_number((length * fs_uint8array_element_size(view)) as f64);
        }
        fn TypedArray_byteOffset(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let view: Uint8ArrayRecord = fs_uint8array_record(this);
            if fs_uint8array_length(view) < 0 { return new_number(0); }
            return new_number(view.byte_offset as f64);
        }
        fn TypedArray_toStringTag(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            if fs_is_uint8array(this) {
                let view: Uint8ArrayRecord = fs_uint8array_record(this);
                if view.length_tracking & 64 != 0 { return new_static_string(data!("Float32Array"), 12); }
                if view.length_tracking & 128 != 0 { return new_static_string(data!("Float64Array"), 12); }
                if view.length_tracking & 258 == 258 { return new_static_string(data!("BigInt64Array"), 13); }
                if view.length_tracking & 512 != 0 { return new_static_string(data!("BigUint64Array"), 14); }
                if view.length_tracking & 32 != 0 {
                    if view.length_tracking & 2 != 0 { return new_static_string(data!("Int32Array"), 10); }
                    return new_static_string(data!("Uint32Array"), 11);
                }
                if view.length_tracking & 16 != 0 {
                    if view.length_tracking & 2 != 0 { return new_static_string(data!("Int16Array"), 10); }
                    return new_static_string(data!("Uint16Array"), 11);
                }
                if view.length_tracking & 2 != 0 { return new_static_string(data!("Int8Array"), 9); }
                if view.length_tracking & 4 != 0 { return new_static_string(data!("Uint8ClampedArray"), 17); }
                return new_static_string(data!("Uint8Array"), 10);
            }
            return null;
        }
        fn Iterator_identity(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return this;
        }
        fn create_iterator_prototype() -> Object {
            let prototype: Object = create_object();
            let identity: Function = fs_named_builtin(new_function(global_scope as Scope, Iterator_identity, null), data!("[Symbol.iterator]"), 0);
            set_property_sym(prototype, symbol_iterator as Symbol, Property { value: identity, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            return prototype;
        }
        fn fs_iterator_result(value: anyref, done: i32) -> Object {
            // A result object must be distinct on each call. Compact own
            // properties avoid materializing descriptors in the common case.
            let result: Object = create_object();
            fs_define_literal_named(result, data!("value"), value);
            fs_define_literal_named(result, data!("done"), new_boolean(done));
            return result;
        }
        fn fs_array_iterator(target: anyref, kind: i32) -> Object {
            let object: anyref = ToObject(target);
            let iterator: Object = create_object();
            iterator.own_prototype = global_array_iterator_prototype;
            iterator.value = ArrayIteratorRecord { target: object, next_index: 0.0, kind: kind };
            return iterator;
        }
        fn Array_values(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_array_iterator(this, 1);
        }
        fn Array_keys(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_array_iterator(this, 0);
        }
        fn Array_entries(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_array_iterator(this, 2);
        }
        fn fs_array_iterator_length(target: anyref) -> f64 {
            if ref_test!(target, Array) { return (target as Array).length as f64; }
            return LengthOfArrayLike(target).value;
        }
        fn fs_array_iterator_value(target: anyref, index: f64) -> anyref {
            if ref_test!(target, Array) {
                if ref_test!((target as Array).properties, null) && index >= 0.0 && index <= 2147483647.0 {
                    // Holes still use the inherited-property fallback.
                    return get_array_element(target, index as i32);
                }
            }
            return get_property_value_str(target, NumberToString(new_number(index), 10));
        }
        fn fs_uint8array_iterator(this: anyref, kind: i32) -> Object {
            let view: Uint8ArrayRecord = fs_uint8array_record(this);
            if fs_uint8array_length(view) < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Uint8Array is out of bounds"))); }
            let iterator: Object = create_object();
            iterator.own_prototype = global_array_iterator_prototype;
            iterator.value = Uint8ArrayIteratorRecord { target: this as Object, next_index: 0, kind: kind };
            return iterator;
        }
        fn TypedArray_values(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_uint8array_iterator(this, 1);
        }
        fn TypedArray_keys(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_uint8array_iterator(this, 0);
        }
        fn TypedArray_entries(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_uint8array_iterator(this, 2);
        }
        fn TypedArray_reverse(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let view: Uint8ArrayRecord = fs_uint8array_record(this);
            let length: i32 = fs_uint8array_length(view);
            if length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }
            // Reverse the raw element representations in place. This avoids
            // allocating boxed Numbers/BigInts and preserves float NaN bits.
            let bytes: ArrayBufferBytes = fs_arraybuffer_record(view.buffer).bytes;
            let element_size: i32 = fs_uint8array_element_size(view);
            let lower: i32 = 0;
            let upper: i32 = length - 1;
            while lower < upper {
                let lower_offset: i32 = view.byte_offset + lower * element_size;
                let upper_offset: i32 = view.byte_offset + upper * element_size;
                let byte_index: i32 = 0;
                while byte_index < element_size {
                    let saved: i32 = bytes[lower_offset + byte_index] as i32;
                    bytes[lower_offset + byte_index] = bytes[upper_offset + byte_index] as i32;
                    bytes[upper_offset + byte_index] = saved;
                    byte_index += 1;
                }
                lower += 1;
                upper -= 1;
            }
            return this;
        }
        fn TypedArray_copyWithin(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let view: Uint8ArrayRecord = fs_uint8array_record(this);
            // Validate and capture length before any argument coercion. The
            // coercions below are observable and may resize the backing buffer.
            let length: i32 = fs_uint8array_length(view);
            if length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }
            let target_value: Number = ToIntegerOrInfinity(first_argument_or_null(arguments));
            let start_value: Number = ToIntegerOrInfinity(second_argument_or_null(arguments));
            let end: i32 = length;
            // JS undefined is Wasm null. JS null is a distinct i31 value and
            // must still go through ToIntegerOrInfinity (which yields 0).
            if len!(arguments) > 2 {
                if !ref_test!(arguments[2], null) {
                    let end_value: Number = ToIntegerOrInfinity(arguments[2]);
                    end = fs_typedarray_clamp_relative_index(end_value, length);
                }
            }
            let target: i32 = fs_typedarray_clamp_relative_index(target_value, length);
            let start: i32 = fs_typedarray_clamp_relative_index(start_value, length);
            let count: i32 = end - start;
            if count > length - target { count = length - target; }
            if count <= 0 { return this; }
            // Copy bytes in memmove order so overlapping ranges need no
            // temporary buffer and preserve exact float/BigInt representations.
            let size: i32 = fs_uint8array_element_size(view);
            let source: i32 = view.byte_offset + start * size;
            let destination: i32 = view.byte_offset + target * size;
            let byte_count: i32 = count * size;
            let current_buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
            if fs_uint8array_length_for(view, current_buffer, current_buffer.bytes) < 0 {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds")));
            }
            let bytes: ArrayBufferBytes = current_buffer.bytes;
            let buffer_byte_limit: i32 = len!(bytes);
            if destination > source && destination < source + byte_count {
                let i: i32 = byte_count - 1;
                while i >= 0 {
                    if source + i >= buffer_byte_limit || destination + i >= buffer_byte_limit { break; }
                    bytes[destination + i] = bytes[source + i]; i -= 1;
                }
            } else {
                let i: i32 = 0;
                while i < byte_count {
                    if source + i >= buffer_byte_limit || destination + i >= buffer_byte_limit { break; }
                    bytes[destination + i] = bytes[source + i]; i += 1;
                }
            }
            return this;
        }
        fn TypedArray_fill(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let view: Uint8ArrayRecord = fs_uint8array_record(this);
            let length: i32 = fs_uint8array_length(view);
            if length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }

            // Convert the fill value before either index. This invokes user
            // conversion hooks once; the loop below reuses the encoded element.
            let value: anyref = first_argument_or_null(arguments);
            let is_bigint: i32 = view.length_tracking & 768 != 0;
            let fill_bits: i64 = 0 as i64;
            if is_bigint {
                fill_bits = fs_dataview_bigint_bits(value);
            } else {
                let number: Number = ToNumber(value);
                if view.length_tracking & 128 != 0 { fill_bits = f64_to_bits!(number.value); }
                else if view.length_tracking & 64 != 0 { fill_bits = f32_to_bits!(number.value as f32) as i64; }
                else { fill_bits = fs_bytearray_convert(number, view.length_tracking) as i64; }
            }

            let relative_start: Number = ToIntegerOrInfinity(second_argument_or_null(arguments));
            let start_index: i32 = fs_typedarray_clamp_relative_index(relative_start, length);
            let end_index: i32 = length;
            if len!(arguments) > 2 {
                if !ref_test!(arguments[2], null) {
                    let relative_end: Number = ToIntegerOrInfinity(arguments[2]);
                    end_index = fs_typedarray_clamp_relative_index(relative_end, length);
                }
            }

            // Value and index coercions can resize the buffer. Revalidate only
            // after all conversions, then cap the original end at live length.
            let current_buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
            let current_length: i32 = fs_uint8array_length_for(view, current_buffer, current_buffer.bytes);
            if current_length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }
            let final_index: i32 = end_index;
            if final_index > current_length { final_index = current_length; }
            let bytes: ArrayBufferBytes = current_buffer.bytes;
            let element_size: i32 = fs_uint8array_element_size(view);
            let index: i32 = start_index;
            while index < final_index {
                let offset: i32 = view.byte_offset + index * element_size;
                if is_bigint || view.length_tracking & 128 != 0 {
                    let byte: i32 = 0;
                    while byte < 8 { bytes[offset + byte] = ((fill_bits >> ((byte * 8) as i64)) & (255 as i64)) as i32; byte += 1; }
                } else {
                    fs_typedarray_store_integer(bytes, offset, view.length_tracking, fill_bits);
                }
                index += 1;
            }
            return this;
        }
        fn fs_typedarray_prototype_for_kind(kind: i32) -> anyref {
            if kind & 768 != 0 { if kind & 2 != 0 { return global_bigint64array_prototype; } return global_biguint64array_prototype; }
            if kind & 128 != 0 { return global_float64array_prototype; }
            if kind & 64 != 0 { return global_float32array_prototype; }
            if kind & 32 != 0 { if kind & 2 != 0 { return global_int32array_prototype; } return global_uint32array_prototype; }
            if kind & 16 != 0 { if kind & 2 != 0 { return global_int16array_prototype; } return global_uint16array_prototype; }
            if kind & 4 != 0 { return global_uint8clampedarray_prototype; }
            if kind & 2 != 0 { return global_int8array_prototype; }
            return global_uint8array_prototype;
        }
        fn fs_typedarray_constructor_for_kind(kind: i32) -> anyref {
            if kind & 768 != 0 { if kind & 2 != 0 { return fs_bigint64array_constructor; } return fs_biguint64array_constructor; }
            if kind & 128 != 0 { return fs_float64array_constructor; }
            if kind & 64 != 0 { return fs_float32array_constructor; }
            if kind & 32 != 0 { if kind & 2 != 0 { return fs_int32array_constructor; } return fs_uint32array_constructor; }
            if kind & 16 != 0 { if kind & 2 != 0 { return fs_int16array_constructor; } return fs_uint16array_constructor; }
            if kind & 4 != 0 { return fs_uint8clampedarray_constructor; }
            if kind & 2 != 0 { return fs_int8array_constructor; }
            return fs_uint8array_constructor;
        }
        fn TypedArray_with(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let source: Uint8ArrayRecord = fs_uint8array_record(this);
            // Validate and capture length before either observable conversion.
            let length: i32 = fs_uint8array_length(source);
            if length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }
            let relative_index: Number = ToIntegerOrInfinity(first_argument_or_null(arguments));
            let actual_index: f64 = relative_index.value;
            if actual_index < 0.0 { actual_index += length as f64; }
            // The spec converts the replacement before checking the integer
            // index, so conversion side effects happen even for invalid indexes.
            let replacement: anyref = null;
            let replacement_bigint_bits: i64 = 0 as i64;
            if source.length_tracking & 768 != 0 {
                // IntegerIndexedElementSet's BigInt conversion accepts
                // booleans and performs ToPrimitive(number) before parsing;
                // this helper implements that conversion and returns the
                // modulo-2^64 representation needed by the destination.
                replacement_bigint_bits = fs_dataview_bigint_bits(second_argument_or_null(arguments));
            } else {
                let converted: Number = ToNumber(second_argument_or_null(arguments));
                // ToNumber already returns the boxed Number value. Keep that
                // result rather than allocating a second Number wrapper.
                replacement = converted;
            }
            let current_buffer: ArrayBufferRecord = fs_arraybuffer_record(source.buffer);
            let current_length: i32 = fs_uint8array_length_for(source, current_buffer, current_buffer.bytes);
            if actual_index < 0.0 || current_length < 0 || actual_index >= current_length as f64 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid typed array index")));
            }
            let size: i32 = fs_uint8array_element_size(source);
            let byte_length: i32 = fs_typedarray_byte_length(length, size);
            let result_buffer: Object = fs_uint8array_new_buffer(byte_length);
            let result_bytes: ArrayBufferBytes = fs_arraybuffer_record(result_buffer).bytes;
            // Copy the captured source span in one bulk operation. Conversion
            // has already run, so read current bytes; normal typed-array slots
            // cannot invoke user code, and the copied encoding preserves NaNs.
            // Reads after coercion observe the current view. Index validity
            // was checked against that view; result length remains captured.
            let available: i32 = current_length;
            if available > length { available = length; }
            let copied_bytes: i32 = available * size;
            if copied_bytes > 0 { array_copy(ArrayBufferBytes, ArrayBufferBytes, result_bytes, 0, current_buffer.bytes, source.byte_offset, copied_bytes); }
            if available < length {
                // Missing reads produce undefined. Numeric typed arrays store
                // NaN for that value; BigInt typed arrays throw on conversion.
                let i: i32 = available;
                while i < length {
                    if source.length_tracking & 768 != 0 {
                        throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot convert undefined to a BigInt")));
                    }
                    fs_typedarray_write_value(result_bytes, i * size, source.length_tracking, null);
                    i += 1;
                }
            }
            // The captured index and result length remain fixed if a growable
            // source changes length during coercion.
            if actual_index < length as f64 {
                if source.length_tracking & 768 != 0 { fs_typedarray_write_bigint_bits(result_bytes, (actual_index as i32) * size, replacement_bigint_bits); }
                else { fs_typedarray_write_value(result_bytes, (actual_index as i32) * size, source.length_tracking, replacement); }
            }
            return fs_uint8array_wrap(result_buffer, 0, byte_length, source.length_tracking & 1022, fs_typedarray_prototype_for_kind(source.length_tracking & 1022));
        }
        fn TypedArray_toReversed(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let source: Uint8ArrayRecord = fs_uint8array_record(this);
            // ValidateTypedArray captures the current view length and rejects
            // detached or out-of-bounds views before allocating the result.
            let length: i32 = fs_uint8array_length(source);
            if length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }

            let element_size: i32 = fs_uint8array_element_size(source);
            let byte_length: i32 = fs_typedarray_byte_length(length, element_size);
            let result_buffer: Object = fs_uint8array_new_buffer(byte_length);
            let source_buffer: ArrayBufferRecord = fs_arraybuffer_record(source.buffer);
            let source_bytes: ArrayBufferBytes = source_buffer.bytes;
            let result_bytes: ArrayBufferBytes = fs_arraybuffer_record(result_buffer).bytes;

            // Copy element representations in reverse order. This avoids
            // boxing every numeric/BigInt value and preserves float NaN bits.
            let output_index: i32 = 0;
            while output_index < length {
                let input_offset: i32 = source.byte_offset + (length - 1 - output_index) * element_size;
                let output_offset: i32 = output_index * element_size;
                let byte_index: i32 = 0;
                while byte_index < element_size {
                    result_bytes[output_offset + byte_index] = source_bytes[input_offset + byte_index];
                    byte_index += 1;
                }
                output_index += 1;
            }

            let kind: i32 = source.length_tracking & 1022;
            return fs_uint8array_wrap(result_buffer, 0, byte_length, kind, fs_typedarray_prototype_for_kind(kind));
        }
        fn TypedArray_slice(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let source: Uint8ArrayRecord = fs_uint8array_record(this);
            // ValidateTypedArray before observable index conversions and keep
            // the resulting length witness for both relative endpoints.
            let source_length: i32 = fs_uint8array_length(source);
            if source_length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }
            let begin: Number = ToIntegerOrInfinity(first_argument_or_null(arguments));
            let begin_index: i32 = fs_typedarray_clamp_relative_index(begin, source_length);
            let end_index: i32 = source_length;
            if len!(arguments) > 1 {
                if !ref_test!(arguments[1], null) {
                    let end: Number = ToIntegerOrInfinity(arguments[1]);
                    end_index = fs_typedarray_clamp_relative_index(end, source_length);
                }
            }
            let count: i32 = end_index - begin_index;
            if count < 0 { count = 0; }

            // SpeciesConstructor defaults to this TypedArray's concrete
            // element type. SpeciesCreate requires a constructor result with
            // sufficient length and matching Number/BigInt content type.
            let source_kind: i32 = source.length_tracking & 1022;
            let constructor: anyref = get_property_value(this, data!("constructor"));
            let species: anyref = null;
            if ref_test!(constructor, null) {
                species = fs_typedarray_constructor_for_kind(source_kind);
            } else {
                if !is_object(constructor) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray constructor must be an object"))); }
                species = get_property_value_sym(constructor, symbol_species as Symbol);
                if is_null_or_undefined(species) { species = fs_typedarray_constructor_for_kind(source_kind); }
            }
            if fs_is_constructor(species) == 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray species is not a constructor"))); }
            let result: anyref = fs_array_from_construct(species, create_arguments_1(new_number(count as f64)));
            let target: Uint8ArrayRecord = fs_uint8array_record(result);
            let target_length: i32 = fs_uint8array_length(target);
            if target_length < 0 || target_length < count {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray species result is too small or out of bounds")));
            }
            if (target.length_tracking & 768 != 0) != (source.length_tracking & 768 != 0) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray species has incompatible content type")));
            }

            if count == 0 { return result; }
            let source_buffer: ArrayBufferRecord = fs_arraybuffer_record(source.buffer);
            let target_buffer: ArrayBufferRecord = fs_arraybuffer_record(target.buffer);
            let source_bytes: ArrayBufferBytes = source_buffer.bytes;
            let target_bytes: ArrayBufferBytes = target_buffer.bytes;
            let source_size: i32 = fs_uint8array_element_size(source);
            let target_size: i32 = fs_uint8array_element_size(target);
            let source_start: i32 = source.byte_offset + begin_index * source_size;
            let target_start: i32 = target.byte_offset;
            let source_current_length: i32 = fs_uint8array_length_for(source, source_buffer, source_bytes);
            // A non-empty slice revalidates its source after species code has
            // run. Length-tracking views may have shrunk while remaining valid;
            // copy only through the new live end and leave the target's
            // constructor-initialized tail unchanged.
            if source_current_length < 0 {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray source is detached or out of bounds")));
            }
            let live_end: i32 = end_index;
            if live_end > source_current_length { live_end = source_current_length; }
            count = live_end - begin_index;
            if count < 0 { count = 0; }
            if count == 0 { return result; }
            let shares_buffer: i32 = source.buffer == target.buffer;
            let overlaps: i32 = 0;
            if shares_buffer {
                overlaps = source_start < target_start + count * target_size &&
                    target_start < source_start + count * source_size;
            }
            let target_ahead: i32 = overlaps && target_start > source_start;

            // The ordinary path copies packed bytes directly. A same-type
            // overlapping species view that starts ahead copies bytes in
            // ascending order, so writes may affect later source bytes.
            if source_kind == (target.length_tracking & 1022) &&
                source_current_length >= begin_index + count {
                if target_ahead != 0 {
                    let byte_index: i32 = 0;
                    let byte_count: i32 = count * source_size;
                    while byte_index < byte_count {
                        target_bytes[target_start + byte_index] = source_bytes[source_start + byte_index];
                        byte_index += 1;
                    }
                } else {
                    array_copy(ArrayBufferBytes, ArrayBufferBytes, target_bytes, target_start, source_bytes, source_start, count * source_size);
                }
            } else {
                let i: i32 = 0;
                while i < count {
                    let value: anyref = fs_uint8array_get_index(source, (begin_index + i) as f64);
                    let live_target_bytes: ArrayBufferBytes = target_buffer.bytes;
                    fs_typedarray_write_value(live_target_bytes, target_start + i * target_size, target.length_tracking & 1022, value);
                    i += 1;
                }
            }
            return result;
        }
        fn TypedArray_subarray(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let source: Uint8ArrayRecord = fs_uint8array_record(this);
            let source_length: i32 = fs_uint8array_length(source);
            // Subarray uses a buffer witness but does not ValidateTypedArray:
            // a detached or currently out-of-bounds view has sourceLength 0.
            // Keep that snapshot across user coercions, even if they detach or
            // resize the backing buffer.
            if source_length < 0 { source_length = 0; }

            // Keep the spec's captured length for index clamping; coercions
            // may resize or detach the buffer, but do not replace this witness.
            let begin: Number = ToIntegerOrInfinity(first_argument_or_null(arguments));
            let end_arg: anyref = second_argument_or_null(arguments);
            let end_is_undefined: i32 = ref_test!(end_arg, null);
            let begin_index: i32 = fs_typedarray_clamp_relative_index(begin, source_length);
            let end_index: i32 = source_length;
            if !end_is_undefined {
                let end: Number = ToIntegerOrInfinity(end_arg);
                end_index = fs_typedarray_clamp_relative_index(end, source_length);
            }
            let new_length: i32 = end_index - begin_index;
            if new_length < 0 { new_length = 0; }

            let buffer: ArrayBufferRecord = fs_arraybuffer_record(source.buffer);
            let size: i32 = fs_uint8array_element_size(source);
            let byte_offset: i32 = source.byte_offset + begin_index * size;

            // SpeciesConstructor on the source. The inherited @@species getter
            // on %TypedArray% returns the concrete constructor by default.
            let constructor: anyref = get_property_value(this, data!("constructor"));
            let species: anyref = null;
            if ref_test!(constructor, null) {
                species = fs_typedarray_constructor_for_kind(source.length_tracking & 1022);
            } else {
                if !is_object(constructor) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray constructor must be an object"))); }
                species = get_property_value_sym(constructor, symbol_species as Symbol);
                if is_null_or_undefined(species) { species = fs_typedarray_constructor_for_kind(source.length_tracking & 1022); }
                if fs_is_constructor(species) == 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray species is not a constructor"))); }
            }

            let result: anyref = null;
            if buffer.resizable != 0 && source.length_tracking & 1 != 0 && end_is_undefined != 0 {
                result = fs_array_from_construct(species, create_arguments_2(source.buffer, new_number(byte_offset as f64)));
            } else {
                result = fs_array_from_construct(species, create_arguments_3(source.buffer, new_number(byte_offset as f64), new_number(new_length as f64)));
            }
            let target: Uint8ArrayRecord = fs_uint8array_record(result);
            // TypedArrayCreateFromConstructor always validates the returned
            // TypedArray's bounds, even for buffer/offset/length arguments.
            // It imposes no minimum result length for this argument list.
            if fs_uint8array_length(target) < 0 {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray species result is out of bounds")));
            }
            if (target.length_tracking & 768 != 0) != (source.length_tracking & 768 != 0) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray species has incompatible content type")));
            }
            return result;
        }
        fn fs_typedarray_clamp_relative_index(index: Number, length: i32) -> i32 {
            if index.value == -1.0 / 0.0 { return 0; }
            if index.value == 1.0 / 0.0 { return length; }
            let integer: f64 = index.value;
            if integer < 0.0 { integer = length as f64 + integer; if integer < 0.0 { integer = 0.0; } }
            else if integer > length as f64 { integer = length as f64; }
            return integer as i32;
        }
        // mode 0 is indexOf, 1 is lastIndexOf, and 2 is includes. Typed-array
        // length is captured before fromIndex coercion, while each indexed
        // read remains live so a resize during coercion is observed.
        fn fs_typedarray_search(this: anyref, arguments: JSArgs, mode: i32) -> anyref {
            let view: Uint8ArrayRecord = fs_uint8array_record(this);
            let length: i32 = fs_uint8array_length(view);
            if length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }
            if length == 0 {
                if mode == 2 { return new_boolean(0); }
                return new_number(-1 as f64);
            }
            let search: anyref = first_argument_or_null(arguments);
            let index: f64 = 0.0;
            if mode == 1 { index = (length - 1) as f64; }
            if len!(arguments) > 1 {
                let from: Number = ToIntegerOrInfinity(arguments[1]);
                if mode == 1 {
                    if is_infinity(from) {
                        if from.value < 0.0 { return new_number(-1 as f64); }
                    } else if from.value >= 0.0 {
                        if from.value < index { index = from.value; }
                    } else {
                        index = (length as f64) + from.value;
                    }
                } else {
                    if is_infinity(from) && from.value > 0.0 { if mode == 2 { return new_boolean(0); } return new_number(-1 as f64); }
                    if is_infinity(from) { index = 0.0; }
                    else if from.value >= 0.0 { index = from.value; }
                    else { index = (length as f64) + from.value; if index < 0.0 { index = 0.0; } }
                }
            }
            // For Number typed arrays and primitive Number searches, pin the
            // post-coercion bytes and live view length once. There are no JS
            // callbacks or host crossings in this scan, so the snapshot stays
            // valid for the full operation. This avoids boxing every element
            // and reacquiring the buffer/length on each index.
            if view.length_tracking & 768 == 0 && ref_test!(search, Number) {
                let buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
                let bytes: ArrayBufferBytes = buffer.bytes;
                let live_length: i32 = fs_uint8array_length_for(view, buffer, bytes);
                if live_length >= 0 {
                    let search_number: f64 = (search as Number).value;
                    let search_is_nan: i32 = (search_number != search_number) as i32;
                    let element_size: i32 = fs_uint8array_element_size(view);
                    if mode == 1 {
                        if index >= live_length as f64 { index = (live_length - 1) as f64; }
                        while index >= 0.0 {
                            let offset: i32 = view.byte_offset + (index as i32) * element_size;
                            let numeric_value: f64 = fs_typedarray_read_number(view, bytes, offset, element_size);
                            if numeric_value == search_number { return new_number(index); }
                            index -= 1.0;
                        }
                    } else {
                        if index < live_length as f64 {
                            while index < length as f64 && index < live_length as f64 {
                                let offset: i32 = view.byte_offset + (index as i32) * element_size;
                                let numeric_value: f64 = fs_typedarray_read_number(view, bytes, offset, element_size);
                                let equal: i32 = (numeric_value == search_number) as i32;
                                if mode == 2 && search_is_nan != 0 { equal = (numeric_value != numeric_value) as i32; }
                                if equal != 0 {
                                    if mode == 2 { return new_boolean(1); }
                                    return new_number(index);
                                }
                                index += 1.0;
                            }
                        }
                    }
                    if mode == 2 { return new_boolean(0); }
                    return new_number(-1 as f64);
                }
            }
            if mode == 1 {
                while index >= 0.0 {
                    // indexOf/lastIndexOf perform HasProperty before Get.
                    // A detached or shrunken view has no property at these
                    // captured indices; only includes observes undefined.
                    if fs_uint8array_valid_index(view, index as i64) {
                        let value: anyref = fs_uint8array_get_index(view, index);
                        if strict_equal(value, search) as i32 != 0 { return new_number(index); }
                    }
                    index -= 1.0;
                }
            } else {
                while index < length as f64 {
                    let equal: i32 = 0;
                    if mode == 2 {
                        let value: anyref = fs_uint8array_get_index(view, index);
                        equal = fs_same_value_zero(value, search);
                    } else if fs_uint8array_valid_index(view, index as i64) {
                        let value: anyref = fs_uint8array_get_index(view, index);
                        equal = strict_equal(value, search) as i32;
                    }
                    if equal != 0 {
                        if mode == 2 { return new_boolean(1); }
                        return new_number(index);
                    }
                    index += 1.0;
                }
            }
            if mode == 2 { return new_boolean(0); }
            return new_number(-1 as f64);
        }
        fn TypedArray_indexOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_typedarray_search(this, arguments, 0);
        }
        fn TypedArray_lastIndexOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_typedarray_search(this, arguments, 1);
        }
        fn TypedArray_includes(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_typedarray_search(this, arguments, 2);
        }
        fn fs_typedarray_every_some(this: anyref, arguments: JSArgs, every: i32) -> anyref {
            // ValidateTypedArray and capture the iteration bound before
            // checking the callback. Each element read remains live across
            // callbacks, so shrinking or detaching the buffer yields
            // undefined for later indices while growth does not extend work.
            let view: Uint8ArrayRecord = fs_uint8array_record(this);
            let length: i32 = fs_uint8array_length(view);
            if length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }
            let callback: anyref = first_argument_or_null(arguments);
            if !ref_test!(callback, Function) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray callback must be callable"))); }
            let callback_this: anyref = null;
            if len!(arguments) > 1 { callback_this = arguments[1]; }
            let index: i32 = 0;
            while index < length {
                let value: anyref = fs_uint8array_get_index(view, index as f64);
                let result: anyref = fs_call_explicit(
                    callback as Function,
                    callback_this,
                    // Do not reuse this vector: arguments may escape, and a
                    // generator callback can consume its call arguments later.
                    create_arguments_3(value, new_number(index as f64), this),
                    null,
                );
                let truthy: i32 = is_true(ToBoolean(result));
                if every != 0 && !truthy { return new_boolean(0); }
                if every == 0 && truthy { return new_boolean(1); }
                index += 1;
            }
            return new_boolean(every);
        }
        fn TypedArray_every(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_typedarray_every_some(this, arguments, 1);
        }
        fn TypedArray_some(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_typedarray_every_some(this, arguments, 0);
        }
        fn TypedArray_at(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let view: Uint8ArrayRecord = fs_uint8array_record(this);
            // ValidateTypedArray and capture length before coercing index;
            // valueOf may resize the viewed ArrayBuffer.
            let length: i32 = fs_uint8array_length(view);
            if length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }
            let relative_index: Number = ToIntegerOrInfinity(first_argument_or_null(arguments));
            let index: f64 = relative_index.value;
            if index < 0.0 { index = index + length as f64; }
            if index < 0.0 || index >= length as f64 { return null; }
            // Integer-indexed Get is live: coercion may resize the buffer,
            // making an originally in-range element unavailable.
            return fs_uint8array_get_index(view, index);
        }
        fn fs_typedarray_reduce(this: anyref, arguments: JSArgs, direction: i32) -> anyref {
            let view: Uint8ArrayRecord = fs_uint8array_record(this);
            // Validate once and retain the iteration-length witness. Indexed
            // reads stay live across callbacks, so buffer shrink/detachment
            // yields undefined for later positions without extending work on
            // growth.
            let length: i32 = fs_uint8array_length(view);
            if length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray is out of bounds"))); }
            let callback: anyref = first_argument_or_null(arguments);
            if !ref_test!(callback, Function) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypedArray reducer must be callable"))); }
            let has_initial: i32 = len!(arguments) > 1;
            if length == 0 && !has_initial {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Reduce of empty TypedArray with no initial value")));
            }
            let index: i32 = 0;
            if direction != 0 { index = length - 1; }
            let step: i32 = 1;
            if direction != 0 { step = -1; }
            let accumulator: anyref = null;
            if has_initial {
                accumulator = arguments[1];
            } else {
                accumulator = fs_uint8array_get_index(view, index as f64);
                index += step;
            }
            // Reuse the private call-argument vector for each callback. The
            // callee receives ordinary copied argument bindings, so retaining
            // its arguments object cannot observe later mutations here.
            let callback_args: JSArgs = [null; 4];
            callback_args[3] = this;
            while (direction == 0 && index < length) || (direction != 0 && index >= 0) {
                callback_args[0] = accumulator;
                callback_args[1] = fs_uint8array_get_index(view, index as f64);
                callback_args[2] = new_number(index as f64);
                accumulator = call_function(callback as Function, null, callback_args, null);
                index += step;
            }
            return accumulator;
        }
        fn TypedArray_reduce(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_typedarray_reduce(this, arguments, 0);
        }
        fn TypedArray_reduceRight(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_typedarray_reduce(this, arguments, 1);
        }
        fn ArrayIterator_next(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            if !ref_test!(this, Object) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Array iterator receiver required"))); }
            let state: anyref = (this as Object).value;
            if ref_test!(state, ArrayIteratorRecord) {
                let array_iterator: ArrayIteratorRecord = state as ArrayIteratorRecord;
                if ref_test!(array_iterator.target, null) { return fs_iterator_result(null, 1); }
                let array_target: anyref = array_iterator.target;
                let array_length: f64 = fs_array_iterator_length(array_target);
                let array_index: f64 = array_iterator.next_index;
                if array_index >= array_length {
                    array_iterator.target = null;
                    return fs_iterator_result(null, 1);
                }
                array_iterator.next_index = array_index + 1.0;
                if array_iterator.kind == 0 { return fs_iterator_result(new_number(array_index), 0); }
                let array_value: anyref = fs_array_iterator_value(array_target, array_index);
                if array_iterator.kind == 1 { return fs_iterator_result(array_value, 0); }
                let pair: Array = create_array(2);
                let elements: AnyrefArray = pair.array;
                elements[0] = new_number(array_index);
                elements[1] = array_value;
                return fs_iterator_result(pair, 0);
            }
            if !ref_test!(state, Uint8ArrayIteratorRecord) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Array iterator receiver required"))); }
            let iterator: Uint8ArrayIteratorRecord = state as Uint8ArrayIteratorRecord;
            if ref_test!(iterator.target, null) { return fs_iterator_result(null, 1); }
            let view: Uint8ArrayRecord = fs_uint8array_record(iterator.target as Object);
            let buffer: ArrayBufferRecord = fs_arraybuffer_record(view.buffer);
            let bytes: ArrayBufferBytes = buffer.bytes;
            let length: i32 = fs_uint8array_length_for(view, buffer, bytes);
            if length < 0 { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Uint8Array is out of bounds"))); }
            let index: i32 = iterator.next_index;
            if index >= length {
                iterator.target = null;
                return fs_iterator_result(null, 1);
            }
            iterator.next_index = index + 1;
            if iterator.kind == 0 { return fs_iterator_result(new_number(index as f64), 0); }
            let element_size: i32 = fs_uint8array_element_size(view);
            let byte_offset: i32 = view.byte_offset + index * element_size;
            let value: anyref = fs_typedarray_read_value(view, bytes, byte_offset, element_size);
            if iterator.kind == 1 { return fs_iterator_result(value, 0); }
            let pair: Array = create_array(2);
            let elements: AnyrefArray = pair.array;
            elements[0] = new_number(index as f64);
            elements[1] = value;
            return fs_iterator_result(pair, 0);
        }

        fn String_iterator(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            if is_null_or_undefined(this) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("String.prototype[Symbol.iterator] called on null or undefined")));
            }
            let text: anyref = this;
            if !ref_test!(this, String) && !ref_test!(this, StaticString) { text = ToString(this); }
            let iterator: Object = create_object();
            iterator.own_prototype = global_string_iterator_prototype;
            iterator.value = StringIteratorRecord { target: text, next_index: 0 };
            return iterator;
        }

        fn StringIterator_next(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            if !ref_test!(this, Object) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("String iterator receiver required")));
            }
            let state: anyref = (this as Object).value;
            if !ref_test!(state, StringIteratorRecord) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("String iterator receiver required")));
            }
            let iterator: StringIteratorRecord = state as StringIteratorRecord;
            let text: anyref = iterator.target;
            if ref_test!(text, null) { return fs_iterator_result(null, 1); }
            let length: i32 = fs_regex_string_length(text);
            let start: i32 = iterator.next_index;
            if start >= length {
                iterator.target = null;
                return fs_iterator_result(null, 1);
            }
            let end: i32 = start + 1;
            let first: i32 = fs_regex_string_code(text, start);
            if first >= 0xd800 && first <= 0xdbff && end < length {
                let second: i32 = fs_regex_string_code(text, end);
                if second >= 0xdc00 && second <= 0xdfff { end += 1; }
            }
            iterator.next_index = end;
            return fs_iterator_result(fs_indexed_slice(text, start, end, length), 0);
        }

        fn fs_binary_getter(target: Object, name: i32, getter: Function) {
            set_property(target, name, Property {
                value: AccessorMethod { get: getter, set: null },
                flags: PROPERTY_IS_GETTER | PROPERTY_CONFIGURABLE, key: 0
            });
        }

        fn fs_setup_binary_globals() {
            let arraybuffer: Function = fs_named_builtin(new_function(global_scope as Scope, ArrayBuffer_constructor, null), data!("ArrayBuffer"), 1);
            fs_arraybuffer_constructor = arraybuffer;
            arraybuffer.builtin = 1;
            let arraybuffer_prototype: Object = create_object();
            global_arraybuffer_prototype = arraybuffer_prototype;
            set_property(arraybuffer, data!("prototype"), create_bare_property(arraybuffer_prototype));
            set_property(arraybuffer_prototype, data!("constructor"), Property { value: arraybuffer, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            fs_binary_getter(arraybuffer_prototype, data!("byteLength"), fs_named_builtin(new_function(global_scope as Scope, ArrayBuffer_byteLength, null), data!("get byteLength"), 0));
            fs_binary_getter(arraybuffer_prototype, data!("detached"), fs_named_builtin(new_function(global_scope as Scope, ArrayBuffer_detached, null), data!("get detached"), 0));
            fs_binary_getter(arraybuffer_prototype, data!("maxByteLength"), fs_named_builtin(new_function(global_scope as Scope, ArrayBuffer_maxByteLength, null), data!("get maxByteLength"), 0));
            fs_binary_getter(arraybuffer_prototype, data!("resizable"), fs_named_builtin(new_function(global_scope as Scope, ArrayBuffer_resizable, null), data!("get resizable"), 0));
            set_property(arraybuffer_prototype, data!("resize"), Property { value: fs_named_builtin(new_function(global_scope as Scope, ArrayBuffer_resize, null), data!("resize"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(arraybuffer_prototype, data!("transfer"), Property { value: fs_named_builtin(new_function(global_scope as Scope, ArrayBuffer_transfer, null), data!("transfer"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(arraybuffer_prototype, data!("transferToFixedLength"), Property { value: fs_named_builtin(new_function(global_scope as Scope, ArrayBuffer_transfer_to_fixed_length, null), data!("transferToFixedLength"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(arraybuffer, data!("isView"), Property { value: fs_named_builtin(new_function(global_scope as Scope, ArrayBuffer_isView, null), data!("isView"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property_sym(arraybuffer_prototype, symbol_to_string_tag as Symbol, Property { value: new_static_string(data!("ArrayBuffer"), 11), flags: PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("ArrayBuffer"), arraybuffer, VARIABLE_VAR);

            let dataview: Function = fs_named_builtin(new_function(global_scope as Scope, DataView_constructor, null), data!("DataView"), 1);
            fs_dataview_constructor = dataview;
            dataview.builtin = 1;
            let dataview_prototype: Object = create_object();
            global_dataview_prototype = dataview_prototype;
            set_property(dataview, data!("prototype"), create_bare_property(dataview_prototype));
            set_property(dataview_prototype, data!("constructor"), Property { value: dataview, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            fs_binary_getter(dataview_prototype, data!("buffer"), fs_named_builtin(new_function(global_scope as Scope, DataView_buffer, null), data!("get buffer"), 0));
            fs_binary_getter(dataview_prototype, data!("byteLength"), fs_named_builtin(new_function(global_scope as Scope, DataView_byteLength, null), data!("get byteLength"), 0));
            fs_binary_getter(dataview_prototype, data!("byteOffset"), fs_named_builtin(new_function(global_scope as Scope, DataView_byteOffset, null), data!("get byteOffset"), 0));
            set_property(dataview_prototype, data!("getUint8"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_getUint8, null), data!("getUint8"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("getInt8"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_getInt8, null), data!("getInt8"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("setUint8"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_setUint8, null), data!("setUint8"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("setInt8"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_setUint8, null), data!("setInt8"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("getUint16"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_getUint16, null), data!("getUint16"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("getInt16"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_getInt16, null), data!("getInt16"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("getUint32"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_getUint32, null), data!("getUint32"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("getInt32"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_getInt32, null), data!("getInt32"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("setUint16"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_setInt16, null), data!("setUint16"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("setInt16"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_setInt16, null), data!("setInt16"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("setUint32"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_setInt32, null), data!("setUint32"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("setInt32"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_setInt32, null), data!("setInt32"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("getFloat32"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_getFloat32, null), data!("getFloat32"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("getFloat16"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_getFloat16, null), data!("getFloat16"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("getFloat64"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_getFloat64, null), data!("getFloat64"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("setFloat16"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_setFloat16, null), data!("setFloat16"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("setFloat32"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_setFloat32, null), data!("setFloat32"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("setFloat64"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_setFloat64, null), data!("setFloat64"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("getBigInt64"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_getBigInt64, null), data!("getBigInt64"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("getBigUint64"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_getBigUint64, null), data!("getBigUint64"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("setBigInt64"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_setBigInt64, null), data!("setBigInt64"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(dataview_prototype, data!("setBigUint64"), Property { value: fs_named_builtin(new_function(global_scope as Scope, DataView_setBigInt64, null), data!("setBigUint64"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property_sym(dataview_prototype, symbol_to_string_tag as Symbol, Property { value: new_static_string(data!("DataView"), 8), flags: PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("DataView"), dataview, VARIABLE_VAR);

            let typedarray: Function = fs_named_builtin(new_function(global_scope as Scope, TypedArray_constructor, null), data!("TypedArray"), 0);
            fs_typedarray_constructor = typedarray;
            typedarray.builtin = 1;
            set_property_sym(typedarray, symbol_species as Symbol, Property { value: AccessorMethod { get: fs_named_builtin(new_function(global_scope as Scope, TypedArray_species, null), data!("get [Symbol.species]"), 0), set: null }, flags: PROPERTY_IS_GETTER | PROPERTY_CONFIGURABLE, key: 0 });
            let iterator_prototype: Object = global_iterator_prototype as Object;
            let array_iterator_prototype: Object = create_object();
            array_iterator_prototype.own_prototype = iterator_prototype;
            global_array_iterator_prototype = array_iterator_prototype;
            let array_iterator_next: Function = fs_named_builtin(new_function(global_scope as Scope, ArrayIterator_next, null), data!("next"), 0);
            global_array_iterator_next = array_iterator_next;
            set_property(array_iterator_prototype, data!("next"), Property { value: array_iterator_next, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property_sym(array_iterator_prototype, symbol_to_string_tag as Symbol, Property { value: new_static_string(data!("Array Iterator"), 14), flags: PROPERTY_CONFIGURABLE, key: 0 });
            let typedarray_prototype: Object = create_object();
            global_typedarray_prototype = typedarray_prototype;
            set_property(typedarray, data!("prototype"), create_bare_property(typedarray_prototype));
            set_property(typedarray_prototype, data!("constructor"), Property { value: typedarray, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            fs_binary_getter(typedarray_prototype, data!("buffer"), fs_named_builtin(new_function(global_scope as Scope, TypedArray_buffer, null), data!("get buffer"), 0));
            fs_binary_getter(typedarray_prototype, data!("length"), fs_named_builtin(new_function(global_scope as Scope, TypedArray_length, null), data!("get length"), 0));
            fs_binary_getter(typedarray_prototype, data!("byteLength"), fs_named_builtin(new_function(global_scope as Scope, TypedArray_byteLength, null), data!("get byteLength"), 0));
            fs_binary_getter(typedarray_prototype, data!("byteOffset"), fs_named_builtin(new_function(global_scope as Scope, TypedArray_byteOffset, null), data!("get byteOffset"), 0));
            let tag_getter: Function = fs_named_builtin(new_function(global_scope as Scope, TypedArray_toStringTag, null), data!("get [Symbol.toStringTag]"), 0);
            set_property_sym(typedarray_prototype, symbol_to_string_tag as Symbol, Property { value: AccessorMethod { get: tag_getter, set: null }, flags: PROPERTY_IS_GETTER | PROPERTY_CONFIGURABLE, key: 0 });
            let values: Function = fs_named_builtin(new_function(global_scope as Scope, TypedArray_values, null), data!("values"), 0);
            set_property(typedarray_prototype, data!("values"), Property { value: values, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property_sym(typedarray_prototype, symbol_iterator as Symbol, Property { value: values, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("keys"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_keys, null), data!("keys"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("entries"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_entries, null), data!("entries"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("at"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_at, null), data!("at"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("includes"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_includes, null), data!("includes"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("indexOf"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_indexOf, null), data!("indexOf"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("lastIndexOf"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_lastIndexOf, null), data!("lastIndexOf"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("every"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_every, null), data!("every"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("reduce"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_reduce, null), data!("reduce"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("reduceRight"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_reduceRight, null), data!("reduceRight"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("some"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_some, null), data!("some"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("reverse"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_reverse, null), data!("reverse"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("copyWithin"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_copyWithin, null), data!("copyWithin"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("fill"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_fill, null), data!("fill"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("with"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_with, null), data!("with"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("toReversed"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_toReversed, null), data!("toReversed"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("slice"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_slice, null), data!("slice"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("subarray"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_subarray, null), data!("subarray"), 2), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(typedarray_prototype, data!("set"), Property { value: fs_named_builtin(new_function(global_scope as Scope, TypedArray_set, null), data!("set"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });

            let uint8array: Function = fs_named_builtin(new_function(global_scope as Scope, Uint8Array_constructor, null), data!("Uint8Array"), 3);
            fs_uint8array_constructor = uint8array;
            uint8array.builtin = 1;
            uint8array.own_prototype = typedarray;
            let uint8array_prototype: Object = create_object();
            uint8array_prototype.own_prototype = typedarray_prototype;
            global_uint8array_prototype = uint8array_prototype;
            set_property(uint8array, data!("prototype"), create_bare_property(uint8array_prototype));
            set_property(uint8array, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(1)));
            set_property(uint8array_prototype, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(1)));
            set_property(uint8array_prototype, data!("constructor"), Property { value: uint8array, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(uint8array_prototype, data!("setFromBase64"), Property { value: fs_named_builtin(new_function(global_scope as Scope, Uint8Array_setFromBase64, null), data!("setFromBase64"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("Uint8Array"), uint8array, VARIABLE_VAR);

            let int8array: Function = fs_named_builtin(new_function(global_scope as Scope, Int8Array_constructor, null), data!("Int8Array"), 3);
            fs_int8array_constructor = int8array;
            int8array.builtin = 1;
            int8array.own_prototype = typedarray;
            let int8array_prototype: Object = create_object();
            int8array_prototype.own_prototype = typedarray_prototype;
            global_int8array_prototype = int8array_prototype;
            set_property(int8array, data!("prototype"), create_bare_property(int8array_prototype));
            set_property(int8array, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(1)));
            set_property(int8array_prototype, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(1)));
            set_property(int8array_prototype, data!("constructor"), Property { value: int8array, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("Int8Array"), int8array, VARIABLE_VAR);

            let uint16array: Function = fs_named_builtin(new_function(global_scope as Scope, Uint16Array_constructor, null), data!("Uint16Array"), 3);
            fs_uint16array_constructor = uint16array;
            uint16array.builtin = 1;
            uint16array.own_prototype = typedarray;
            let uint16array_prototype: Object = create_object();
            uint16array_prototype.own_prototype = typedarray_prototype;
            global_uint16array_prototype = uint16array_prototype;
            set_property(uint16array, data!("prototype"), create_bare_property(uint16array_prototype));
            set_property(uint16array, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(2)));
            set_property(uint16array_prototype, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(2)));
            set_property(uint16array_prototype, data!("constructor"), Property { value: uint16array, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("Uint16Array"), uint16array, VARIABLE_VAR);

            let int16array: Function = fs_named_builtin(new_function(global_scope as Scope, Int16Array_constructor, null), data!("Int16Array"), 3);
            fs_int16array_constructor = int16array;
            int16array.builtin = 1;
            int16array.own_prototype = typedarray;
            let int16array_prototype: Object = create_object();
            int16array_prototype.own_prototype = typedarray_prototype;
            global_int16array_prototype = int16array_prototype;
            set_property(int16array, data!("prototype"), create_bare_property(int16array_prototype));
            set_property(int16array, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(2)));
            set_property(int16array_prototype, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(2)));
            set_property(int16array_prototype, data!("constructor"), Property { value: int16array, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("Int16Array"), int16array, VARIABLE_VAR);

            let uint32array: Function = fs_named_builtin(new_function(global_scope as Scope, Uint32Array_constructor, null), data!("Uint32Array"), 3);
            fs_uint32array_constructor = uint32array;
            uint32array.builtin = 1;
            uint32array.own_prototype = typedarray;
            let uint32array_prototype: Object = create_object();
            uint32array_prototype.own_prototype = typedarray_prototype;
            global_uint32array_prototype = uint32array_prototype;
            set_property(uint32array, data!("prototype"), create_bare_property(uint32array_prototype));
            set_property(uint32array, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(4)));
            set_property(uint32array_prototype, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(4)));
            set_property(uint32array_prototype, data!("constructor"), Property { value: uint32array, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("Uint32Array"), uint32array, VARIABLE_VAR);

            let int32array: Function = fs_named_builtin(new_function(global_scope as Scope, Int32Array_constructor, null), data!("Int32Array"), 3);
            fs_int32array_constructor = int32array;
            int32array.builtin = 1;
            int32array.own_prototype = typedarray;
            let int32array_prototype: Object = create_object();
            int32array_prototype.own_prototype = typedarray_prototype;
            global_int32array_prototype = int32array_prototype;
            set_property(int32array, data!("prototype"), create_bare_property(int32array_prototype));
            set_property(int32array, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(4)));
            set_property(int32array_prototype, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(4)));
            set_property(int32array_prototype, data!("constructor"), Property { value: int32array, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("Int32Array"), int32array, VARIABLE_VAR);

            let float32array: Function = fs_named_builtin(new_function(global_scope as Scope, Float32Array_constructor, null), data!("Float32Array"), 3);
            fs_float32array_constructor = float32array;
            float32array.builtin = 1;
            float32array.own_prototype = typedarray;
            let float32array_prototype: Object = create_object();
            float32array_prototype.own_prototype = typedarray_prototype;
            global_float32array_prototype = float32array_prototype;
            set_property(float32array, data!("prototype"), create_bare_property(float32array_prototype));
            set_property(float32array, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(4)));
            set_property(float32array_prototype, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(4)));
            set_property(float32array_prototype, data!("constructor"), Property { value: float32array, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("Float32Array"), float32array, VARIABLE_VAR);

            let float64array: Function = fs_named_builtin(new_function(global_scope as Scope, Float64Array_constructor, null), data!("Float64Array"), 3);
            fs_float64array_constructor = float64array;
            float64array.builtin = 1;
            float64array.own_prototype = typedarray;
            let float64array_prototype: Object = create_object();
            float64array_prototype.own_prototype = typedarray_prototype;
            global_float64array_prototype = float64array_prototype;
            set_property(float64array, data!("prototype"), create_bare_property(float64array_prototype));
            set_property(float64array, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(8)));
            set_property(float64array_prototype, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(8)));
            set_property(float64array_prototype, data!("constructor"), Property { value: float64array, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("Float64Array"), float64array, VARIABLE_VAR);

            let bigint64array: Function = fs_named_builtin(new_function(global_scope as Scope, BigInt64Array_constructor, null), data!("BigInt64Array"), 3);
            fs_bigint64array_constructor = bigint64array;
            bigint64array.builtin = 1;
            bigint64array.own_prototype = typedarray;
            let bigint64array_prototype: Object = create_object();
            bigint64array_prototype.own_prototype = typedarray_prototype;
            global_bigint64array_prototype = bigint64array_prototype;
            set_property(bigint64array, data!("prototype"), create_bare_property(bigint64array_prototype));
            set_property(bigint64array, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(8)));
            set_property(bigint64array_prototype, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(8)));
            set_property(bigint64array_prototype, data!("constructor"), Property { value: bigint64array, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("BigInt64Array"), bigint64array, VARIABLE_VAR);

            let biguint64array: Function = fs_named_builtin(new_function(global_scope as Scope, BigUint64Array_constructor, null), data!("BigUint64Array"), 3);
            fs_biguint64array_constructor = biguint64array;
            biguint64array.builtin = 1;
            biguint64array.own_prototype = typedarray;
            let biguint64array_prototype: Object = create_object();
            biguint64array_prototype.own_prototype = typedarray_prototype;
            global_biguint64array_prototype = biguint64array_prototype;
            set_property(biguint64array, data!("prototype"), create_bare_property(biguint64array_prototype));
            set_property(biguint64array, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(8)));
            set_property(biguint64array_prototype, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(8)));
            set_property(biguint64array_prototype, data!("constructor"), Property { value: biguint64array, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("BigUint64Array"), biguint64array, VARIABLE_VAR);

            let uint8clampedarray: Function = fs_named_builtin(new_function(global_scope as Scope, Uint8ClampedArray_constructor, null), data!("Uint8ClampedArray"), 3);
            fs_uint8clampedarray_constructor = uint8clampedarray;
            uint8clampedarray.builtin = 1;
            uint8clampedarray.own_prototype = typedarray;
            let uint8clampedarray_prototype: Object = create_object();
            uint8clampedarray_prototype.own_prototype = typedarray_prototype;
            global_uint8clampedarray_prototype = uint8clampedarray_prototype;
            set_property(uint8clampedarray, data!("prototype"), create_bare_property(uint8clampedarray_prototype));
            set_property(uint8clampedarray, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(1)));
            set_property(uint8clampedarray_prototype, data!("BYTES_PER_ELEMENT"), create_bare_property(new_number(1)));
            set_property(uint8clampedarray_prototype, data!("constructor"), Property { value: uint8clampedarray, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("Uint8ClampedArray"), uint8clampedarray, VARIABLE_VAR);
        }

        fn ToIntegerOrInfinity(value: anyref) -> Number {
            let number: Number = ToNumber(value);
            if is_nan(number) || (number.value == 0 as f64) {
                return new_number(0 as f64);
            }
            let f: f64 = number.value;
            return new_number(trunc!(f));
        }

        fn ToNumber(target: anyref) -> Number {
            let result_i31ref: i31ref;
            let str: String;
            if ref_test!(target, null) {
                return new_number(f64::NAN);
            }

            if ref_test!(target, Number) {
                return target as Number;
            }

            if is_null(target) || is_false(target) {
                return new_number(0);
            }

            if is_true(target) {
                return new_number(1);
            }

            if ref_test!(target, Symbol) {
                let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot convert a Symbol value to a number"));
                throw!(JSException, error);
            }

            if ref_test!(target, BigInt) {
                let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot convert a BigInt value to a number"));
                throw!(JSException, error);
            }

            if ref_test!(target, StaticString) {
                str = convert_static_string_to_string(target as StaticString);
                return StringToNumber(str);
            }

            if ref_test!(target, String) {
                return StringToNumber(target as String);
            }

            return ToNumber(ToPrimitive(target, TO_PRIMITIVE_NUMBER));
        }

        // ToInt32 truncates modulo 2^32, including NaN, infinities, and values
        // outside the range of Wasm's trapping float-to-integer conversion.
        fn ToInt32(target: anyref) -> i32 {
            let value: f64 = ToNumber(target).value;
            // Guard the trapping conversion. Truncate once, then retain the
            // low 32 bits; all excluded values keep the modulo slow path.
            if (value >= -9223372036854775808.0) && (value < 9223372036854775808.0) {
                return value as i64 as i32;
            }
            if (value > -19342813113834066795298816.0) && (value < 19342813113834066795298816.0) {
                let quotient: f64 = value / 4294967296.0;
                let reduced: f64 = value - trunc!(quotient) * 4294967296.0;
                return reduced as i64 as i32;
            }
            return 0;
        }

        fn ToNumeric(target: anyref) -> anyref {
            let mut result: anyref = ToPrimitive(target, TO_PRIMITIVE_NUMBER);
            if ref_test!(result, BigInt) {
                return result;
            }

            return ToNumber(result);
        }

        fn JAWSM_ToPropertyKey(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return ToPropertyKey(first_argument_or_null(arguments));
        }

        fn ToPropertyKey(target: anyref) -> anyref {
            let value: anyref = ToPrimitive(target, TO_PRIMITIVE_STRING);
            if ref_test!(value, Symbol) {
                return value;
            }

            return ToString(value);
        }

        fn JAWSM_ToObject(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return ToObject(first_argument_or_null(arguments));
        }

        fn ToObject(target: anyref) -> anyref {
            if is_null_or_undefined(target) {
                let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot convert null nor undefined to an object"));
                throw!(JSException, error);
            }

            if is_boolean(target) {
                return fs_box_boolean(target, global_boolean_prototype);
            }

            if ref_test!(target, Number) {
                return fs_box_number_object(target as Number, global_number_prototype);
            }

            if ref_test!(target, String) || ref_test!(target, StaticString) {
                return fs_box_string(ToString(target));
            }

            if ref_test!(target, Symbol) {
                return create_symbol_object(target as Symbol);
            }

            if ref_test!(target, BigInt) {
                let object: Object = create_object();
                object.own_prototype = global_bigint_prototype;
                object.value = target;
                return object;
            }

            return target;
        }

        fn create_symbol_object(value: Symbol) -> anyref {
            let obj: Object = create_object();
            obj.own_prototype = global_symbol_prototype;
            obj.value = value;
            return obj;
        }

        fn ToPrimitive(target: anyref, desired_type: i32) -> anyref {
            // Primitive values cannot invoke user coercion hooks. Return before
            // property lookup or allocation (ECMA-262 ToPrimitive, step 2).
            if is_primitive(target) {
                return target;
            }
            let to_primitive_maybe: anyref = get_property_value_sym(target, symbol_to_primitive as Symbol);
            // Nullable Wasm local: initialized in one of the hint branches.
            let hint: anyref;
            let result: anyref;

            if !is_null_or_undefined(to_primitive_maybe) {
                if ref_test!(to_primitive_maybe, Function) {
                    if desired_type == TO_PRIMITIVE_NUMBER {
                        hint = new_static_string(data!("number"), 6);
                    } else if desired_type == TO_PRIMITIVE_STRING {
                        hint = new_static_string(data!("string"), 6);
                    } else {
                        hint = new_static_string(data!("default"), 7);
                    }

                    result = call_function(to_primitive_maybe as Function, target, create_arguments_1(hint), null);

                    if is_primitive(result) {
                        return result;
                    } else {
                        let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot convert object to primitive value"));
                        throw!(JSException, error);
                    }
                } else {
                    let error: anyref = create_error(data!("TypeError"), create_string_from_array("Symbol.toPrimitive value has to be a function"));
                    throw!(JSException, error);
                }
            }
            if desired_type == 0 {
                desired_type = TO_PRIMITIVE_NUMBER;
            }
            return OrdinaryToPrimtive(target, desired_type);
        }

        fn ToBoolean(value: anyref) -> i31ref {
            return cast_ref_to_i32_bool(value) as i31ref;
        }

        fn OrdinaryToPrimtive(target: anyref, desired_type: i32) -> anyref {
            let result: anyref;
            if desired_type == TO_PRIMITIVE_STRING {
                result = try_method(target, data!("toString"));
                if !is_i31ref_value(result, -1) && !is_object(result) {
                    return result;
                }

                result = try_method(target, data!("valueOf"));
                if !is_i31ref_value(result, -1) && !is_object(result) {
                    return result;
                }

                let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot convert object to primitive value"));
                throw!(JSException, error);
            } else {
                result = try_method(target, data!("valueOf"));
                if !is_i31ref_value(result, -1) && !is_object(result) {
                    return result;
                }

                result = try_method(target, data!("toString"));
                if !is_i31ref_value(result, -1) && !is_object(result) {
                    return result;
                }

                let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot convert object to primitive value"));
                throw!(JSException, error);
            }

            return null;
        }

        // Will try to call a method with a given offset. Returns either
        // a result when it was able to call the function or i31ref -1
        // if it was not callable
        fn try_method(target: anyref, offset: i32) -> anyref {
            let maybe_func: anyref;
            let i31_result: i31ref = -1 as i31ref;

            maybe_func = get_property_value(target, offset);
            if ref_test!(maybe_func, Function) {
                return call_function(maybe_func as Function, target, create_arguments_0(), null);
            }

            return i31_result;
        }

        fn is_i31ref_value(value: anyref, expected: i32) -> i32 {
            // TODO: it looks like ref_test!(..., i31ref) will check for a "null i31ref". it would
            // be nice if that can be fixed, otherwise we have to check for null explicitly
            if !ref_test!(value, null) && ref_test!(value, i31ref) {
                let i32_value: i32 = value as i31ref as i32;
                if i32_value == expected {
                    return 1;
                }
            }

            return 0;
        }

        fn string_slice_start(target: String, index_start: i32) -> String {
            let len: i32 = target.length;
            if index_start < 0 {
                index_start = len + index_start;
                if index_start < 0 {
                    index_start = 0;
                }
            } else if index_start >= len {
                return create_empty_string();
            }

            return copy_string(target, index_start, len);
        }

        fn copy_string(target: String, index_start: i32, index_end: i32) -> String {
            let new_string_data: I32Array = [0; index_end - index_start];
            let i: i32 = index_start;
            let length: i32 = target.length;
            let target_data: I32Array = target.data;

            if index_end < 0 {
                index_end = length - 1;
            }

            while i <= index_end {
                new_string_data[i - index_start] = target_data[i];
                i += 1;
            }

            return String {
                data: new_string_data,
                length: index_end - index_start
            };
        }

        fn StringToNumber(target: String) -> Number {
            // Variable declarations
            let mut sign: f64 = 1.0;
            let mut start: i32 = 0;
            let mut value: f64 = 0.0;
            let mut fractional_multiplier: f64 = 0.0;
            let mut exponent_value: i32 = 0;
            let mut exponent_sign: i32 = 1;
            let mut decimal_point_found: i32 = 0;
            let mut decimal_digits: i32 = 0;
            let mut exponent_digits: i32 = 0;
            let mut fraction_digits: i32 = 0;
            let mut exact_mantissa: i64 = 0;
            let mut mantissa_is_exact: i32 = 1;
            let max_exact_integer: i64 = 9007199254740991;
            let mut valid_chars: i32 = 1;
            let mut base: i32 = 10;
            let mut offset: i32 = 0;
            let mut i: i32 = 0;
            let mut c: i32 = ' ';
            let mut digit: f64 = 0.0;
            let mut total_exp: i32 = 0;
            let mut remaining: i32 = 0;
            let mut prev: f64 = 0.0;
            let trimmed: String;
            let data: I32Array;
            let len: i32 = 0;

            // Implementation
            trimmed = string_trim(target);
            data = trimmed.data;
            len = trimmed.length;

            if len == 0 {
                return new_number(0);
            }

            if data[0] == '-' {
                sign = -1.0 as f64;
                start = 1;
            } else if data[0] == '+' {
                start = 1;
            }

            // A sign by itself is not a numeric literal. Check bounds before
            // indexing: the Tarnik boolean operators do not short circuit.
            if start >= len { return new_number(f64::NAN); }
            if data[start] == 'I' {
                if compare_string_range_and_static_string(trimmed, start, len-1, new_static_string(data!("Infinity"), 8)) {
                    return new_number(sign * f64::INFINITY);
                }
            }

            base = 10;
            offset = start;
            if start < len - 1 && data[start] == '0' {
                if data[start+1] == 'x' || data[start+1] == 'X' {
                    base = 16;
                    offset = start + 2;
                } else if data[start+1] == 'o' || data[start+1] == 'O' {
                    base = 8;
                    offset = start + 2;
                } else if data[start+1] == 'b' || data[start+1] == 'B' {
                    base = 2;
                    offset = start + 2;
                }
            }

            if base != 10 {
                // Non-decimal string numeric literals cannot have a sign and
                // must contain at least one digit following the radix prefix.
                if start != 0 || offset >= len { return new_number(f64::NAN); }
                return parse_non_decimal(data, offset, len-1, base, sign);
            }

            i = start;
            while i < len && valid_chars {
                c = data[i];

                if c >= '0' && c <= '9' {
                    decimal_digits += 1;
                    digit = (c - '0') as f64;
                    if mantissa_is_exact {
                        let integer_digit: i64 = (c - '0') as i64;
                        if exact_mantissa > (max_exact_integer - integer_digit) / (10 as i64) {
                            mantissa_is_exact = 0;
                        } else {
                            exact_mantissa = exact_mantissa * (10 as i64) + integer_digit;
                        }
                    }

                    if decimal_point_found {
                        if fraction_digits < 20000 { fraction_digits += 1; }
                        if fractional_multiplier == 0.0 {
                            fractional_multiplier = 0.1;
                        } else {
                            fractional_multiplier = fractional_multiplier * 0.1;
                        }
                        value = value + digit * fractional_multiplier;
                    } else {
                        value = value * 10.0 + digit;
                    }
                } else if c == '.' {
                    if decimal_point_found {
                        valid_chars = 0;
                    }
                    decimal_point_found = 1;
                } else if c == 'e' || c == 'E' {
                    if decimal_digits == 0 { valid_chars = 0; break; }
                    i = i + 1;
                    if i >= len {
                        valid_chars = 0;
                        break;
                    }

                    if data[i] == '+' {
                        i = i + 1;
                    } else if data[i] == '-' {
                        exponent_sign = -1;
                        i = i + 1;
                    }

                    while i < len {
                        c = data[i];
                        if c >= '0' && c <= '9' {
                            exponent_digits += 1;
                            // Saturation avoids wrapping i32 or spending time
                            // proportional to an arbitrarily large exponent.
                            if exponent_value < 10000 {
                                exponent_value = exponent_value * 10 + (c - '0');
                                if exponent_value > 10000 { exponent_value = 10000; }
                            }
                        } else {
                            valid_chars = 0;
                            break;
                        }
                        i = i + 1;
                    }
                    if exponent_digits == 0 { valid_chars = 0; }
                    break;
                } else {
                    valid_chars = 0;
                }

                i = i + 1;
            }

            if !valid_chars || decimal_digits == 0 {
                return new_number(f64::NAN);
            }

            // Both operands are exact binary64 integers in this range. One
            // IEEE-754 operation then rounds the mathematical decimal once.
            // The range is far from subnormal and overflow boundaries.
            let decimal_exponent: i32 = exponent_sign * exponent_value - fraction_digits;
            // 10^0 through 10^22 are exactly representable: 5^22 < 2^53.
            if mantissa_is_exact && decimal_exponent >= -22 && decimal_exponent <= 22 {
                let factor: f64 = 1.0;
                let steps: i32 = decimal_exponent;
                if steps < 0 { steps = -steps; }
                while steps > 0 { factor = factor * (10 as f64); steps -= 1; }
                let result: f64 = exact_mantissa as f64;
                if decimal_exponent < 0 { result = result / factor; }
                else { result = result * factor; }
                return new_number(sign * result);
            }

            // In particular, do not loop thousands of times for "0e...".
            if value == 0.0 { return new_number(sign * value); }
            total_exp = exponent_sign * exponent_value;
            if total_exp > 0 {
                remaining = total_exp;
                while remaining > 0 {
                    if value == f64::INFINITY || value == f64::NEG_INFINITY {
                        break;
                    }

                    value = value * 10.0;
                    remaining = remaining - 1;
                }
            } else if total_exp < 0 {
                remaining = -total_exp;
                while remaining > 0 {
                    prev = value;
                    value = value / 10.0;
                    if value == prev {
                        value = 0.0;
                        break;
                    }
                    remaining = remaining - 1;
                }
            }

            value = value * sign;
            if value == 0.0 && sign < 0.0 {
                value = -0.0 as f64;
            }

            return new_number(value);
        }

        fn parse_non_decimal(data: I32Array, start: i32, end: i32, base: i32, sign: f64) -> Number {
            // Variable declarations
            let mut value: f64 = 0.0;
            let mut i: i32 = start;
            let mut c: i32 = ' ';
            let mut digit: f64 = 0.0;
            let mut numeric_value: i32 = 0;
            let mut needs_rounding: i32 = 0;

            // Implementation
            while i <= end {
                c = data[i];
                numeric_value = c;
                digit = 0.0;

                if c >= '0' && c <= '9' {
                    digit = (numeric_value - '0') as f64;
                } else if c >= 'a' && c <= 'f' {
                    digit = (numeric_value - 'a' + 10) as f64;
                } else if c >= 'A' && c <= 'F' {
                    digit = (numeric_value - 'A' + 10) as f64;
                } else {
                    return new_number(f64::NAN);
                }

                if digit >= base as f64 {
                    return new_number(f64::NAN);
                }

                value = value * base as f64 + digit;
                if value >= (9007199254740992.0 as f64) { needs_rounding = 1; }
                // Continue validating even once the value has overflowed.
                i = i + 1;
            }

            if needs_rounding { return fs_radix_integer_to_number(data, start, end, base); }
            return new_number(sign * value);
        }

        // Binary, octal and hexadecimal digits are powers of two. Round a
        // single 53-bit significand using guard/sticky bits instead of rounding
        // after every source digit. This needs no temporary BigInt allocation.
        fn fs_radix_integer_to_number(data: I32Array, start: i32, end: i32, base: i32) -> Number {
            let width: i32 = 1;
            if base == 8 { width = 3; }
            if base == 16 { width = 4; }
            let significand: f64 = 0.0;
            let kept: i32 = 0;
            let dropped: i32 = 0;
            let guard: i32 = 0;
            let sticky: i32 = 0;
            let last: i32 = 0;
            let started: i32 = 0;
            let i: i32 = start;
            while i <= end {
                let digit: i32 = fs_radix_digit(data[i]);
                let bit_index: i32 = width - 1;
                while bit_index >= 0 {
                    let bit: i32 = (digit >> bit_index) & 1;
                    if bit != 0 { started = 1; }
                    if started != 0 {
                        if kept < 53 {
                            significand = significand * (2 as f64) + (bit as f64);
                            kept += 1;
                            last = bit;
                        } else {
                            if dropped == 0 { guard = bit; } else { sticky = sticky | bit; }
                            // Beyond this bound the result is necessarily Infinity.
                            if dropped < 2048 { dropped += 1; }
                        }
                    }
                    bit_index -= 1;
                }
                i += 1;
            }
            if guard != 0 && (sticky != 0 || last != 0) { significand = significand + (1 as f64); }
            while dropped > 0 {
                significand = significand * (2 as f64);
                if significand == f64::INFINITY { break; }
                dropped -= 1;
            }
            return new_number(significand);
        }
        // fn string_strip_prefix(prefix: String, target: String) -> String {
        //     let mut i: i32 = 0;
        //     let mut j: i32 = 0;
        //     let prefix_len: i32 = prefix.length;
        //     let target_len: i32 = target.length;
        //     let new_string_data: I32Array;
        //
        //     while i < prefix_len && i < target.length {
        //         if prefix.data[i] != target.data[i] {
        //             return target;
        //         }
        //         i += 1;
        //     }
        //
        //     if i == prefix_len {
        //         // we got to the end of the prefix, thus we can strip it
        //         if prefix_len == target_len {
        //             // prefix was the entire string, return an empty string
        //             return String {
        //                 data: [null; 0],
        //                 len: 0
        //             };
        //         }
        //
        //         new_string_data = [null; target_len - prefix_len];
        //         while j < target_len {
        //             new_string_data[j] = target.data[j + i];
        //             j += 1;
        //         }
        //
        //         return String {
        //             data: new_string_data,
        //             len: target_len - prefix_len
        //         };
        //     }
        //
        //     return target;
        // }

        fn fs_is_whitespace(c: i32) -> i32 {
            return ((c >= 9) && (c <= 13)) || (c == 32) || (c == 160) ||
                (c == 5760) || ((c >= 8192) && (c <= 8202)) ||
                (c == 8232) || (c == 8233) || (c == 8239) ||
                (c == 8287) || (c == 12288) || (c == 65279);
        }

        fn string_trim(str: String) -> String {
            let mut i: i32 = 0;
            let old_data: I32Array = str.data;
            let l: i32 = str.length;
            let mut j: i32 = l - 1;
            let new_data: I32Array;
            let mut offset: i32 = 0;

            while i < l {
                if !fs_is_whitespace(old_data[i]) {
                    break;
                }
                i += 1;
            }

            if i == l {
                return create_empty_string();
            }

            while j >= i && fs_is_whitespace(old_data[j]) {
                j -= 1;
            }

            if (i == 0) && (j == l - 1) { return str; }

            new_data = [0; j - i + 1];
            offset = i;

            while i <= j {
                new_data[i - offset] = old_data[i];
                i += 1;
            }

            return String {
                data: new_data,
                length: len!(new_data)
            };
        }

        fn fs_trim_code(value: anyref, index: i32) -> i32 {
            if ref_test!(value, StaticString) {
                let literal: StaticString = value as StaticString;
                return memory::<u16>[literal.offset + index * 2];
            }
            let string: String = value as String;
            let characters: I32Array = string.data;
            return characters[index];
        }

        // Direction 1 trims the start, 2 the end, and 3 both ends. Literal
        // strings are scanned in place; unchanged inputs keep their existing
        // representation. A changed result owns exactly one new code-unit
        // array, copied in bulk when the input is a GC String.
        fn fs_trim_string(this: anyref, direction: i32) -> anyref {
            if is_null_or_undefined(this) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid string receiver")));
            }
            let value: anyref = this;
            if !ref_test!(value, String) && !ref_test!(value, StaticString) { value = ToString(value); }
            let length: i32;
            if ref_test!(value, StaticString) { length = (value as StaticString).length; }
            else { length = (value as String).length; }
            let start: i32 = 0;
            let end: i32 = length;
            if direction & 1 != 0 {
                while start < end {
                    if !fs_is_whitespace(fs_trim_code(value, start)) { break; }
                    start += 1;
                }
            }
            if direction & 2 != 0 {
                while end > start {
                    if !fs_is_whitespace(fs_trim_code(value, end - 1)) { break; }
                    end -= 1;
                }
            }
            if start == 0 && end == length { return value; }
            let output_length: i32 = end - start;
            if output_length == 0 { return new_static_string(data!(""), 0); }
            let result: I32Array = [0; output_length];
            if ref_test!(value, StaticString) {
                let literal: StaticString = value as StaticString;
                let i: i32 = 0;
                while i < output_length {
                    result[i] = memory::<u16>[literal.offset + (start + i) * 2];
                    i += 1;
                }
            } else {
                let string: String = value as String;
                array_copy(I32Array, I32Array, result, 0, string.data, start, output_length);
            }
            return String { data: result, length: output_length };
        }

        fn String_trim(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_trim_string(this, 3);
        }

        fn String_trimStart(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_trim_string(this, 1);
        }

        fn String_trimEnd(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_trim_string(this, 2);
        }

        // Annex B's legacy HTML methods all follow CreateHTML: coerce the
        // receiver first, then (where applicable) coerce and quote-escape the
        // attribute value, and finally assemble one UTF-16 result buffer.
        fn fs_string_create_html(this: anyref, arguments: JSArgs, tag: i32, tag_length: i32, attr_name: i32, attr_name_length: i32) -> anyref {
            let text: anyref = fs_indexed_string_receiver(this);
            let attribute: anyref = null;
            let attribute_length: i32 = 0;
            let escaped_length: i32 = 0;
            if attr_name != 0 {
                attribute = ToString(first_argument_or_null(arguments));
                attribute_length = fs_regex_string_length(attribute);
                let i: i32 = 0;
                while i < attribute_length {
                    if fs_regex_string_code(attribute, i) == 34 {
                        if escaped_length > 2147483642 { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("String is too long"))); }
                        escaped_length += 5;
                    }
                    i += 1;
                }
                if escaped_length > 2147483647 - attribute_length {
                    throw!(JSException, create_error(data!("RangeError"), create_string_from_array("String is too long")));
                }
                escaped_length += attribute_length;
            }
            let text_length: i32 = fs_regex_string_length(text);
            if text_length > 2147483647 - 5 - tag_length * 2 { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("String is too long"))); }
            let total: i32 = 5 + tag_length * 2 + text_length;
            if attr_name != 0 {
                // space + '=' + opening quote + closing quote
                let attribute_overhead: i32 = attr_name_length + 4;
                if escaped_length > 2147483647 - attribute_overhead {
                    throw!(JSException, create_error(data!("RangeError"), create_string_from_array("String is too long")));
                }
                let extra: i32 = attribute_overhead + escaped_length;
                if extra > 2147483647 - total {
                    throw!(JSException, create_error(data!("RangeError"), create_string_from_array("String is too long")));
                }
                total += extra;
            }
            let output: I32Array = [0; total];
            let at: i32 = 0;
            output[at] = 60; at += 1;
            let i: i32 = 0;
            while i < tag_length { output[at] = memory::<u16>[tag + i * 2]; at += 1; i += 1; }
            if attr_name != 0 {
                output[at] = 32; at += 1;
                i = 0;
                while i < attr_name_length { output[at] = memory::<u16>[attr_name + i * 2]; at += 1; i += 1; }
                output[at] = 61; at += 1; output[at] = 34; at += 1;
                if escaped_length == attribute_length && ref_test!(attribute, String) {
                    let attr_text: String = attribute as String;
                    array_copy(I32Array, I32Array, output, at, attr_text.data, 0, attribute_length);
                    at += attribute_length;
                } else {
                    i = 0;
                    while i < attribute_length {
                        let code: i32 = fs_regex_string_code(attribute, i);
                        if code == 34 {
                            output[at] = 38; output[at + 1] = 113; output[at + 2] = 117; output[at + 3] = 111; output[at + 4] = 116; output[at + 5] = 59; at += 6;
                        } else { output[at] = code; at += 1; }
                        i += 1;
                    }
                }
                output[at] = 34; at += 1;
            }
            output[at] = 62; at += 1;
            if ref_test!(text, String) {
                let text_string: String = text as String;
                array_copy(I32Array, I32Array, output, at, text_string.data, 0, text_length);
                at += text_length;
            } else {
                i = 0;
                while i < text_length { output[at] = fs_regex_string_code(text, i); at += 1; i += 1; }
            }
            output[at] = 60; output[at + 1] = 47; at += 2;
            i = 0;
            while i < tag_length { output[at] = memory::<u16>[tag + i * 2]; at += 1; i += 1; }
            output[at] = 62;
            return create_string_from_array(output);
        }

        fn String_anchor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("a"), 1, data!("name"), 4); }
        fn String_big(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("big"), 3, 0, 0); }
        fn String_blink(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("blink"), 5, 0, 0); }
        fn String_bold(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("b"), 1, 0, 0); }
        fn String_fixed(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("tt"), 2, 0, 0); }
        fn String_fontcolor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("font"), 4, data!("color"), 5); }
        fn String_fontsize(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("font"), 4, data!("size"), 4); }
        fn String_italics(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("i"), 1, 0, 0); }
        fn String_link(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("a"), 1, data!("href"), 4); }
        fn String_small(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("small"), 5, 0, 0); }
        fn String_strike(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("strike"), 6, 0, 0); }
        fn String_sub(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("sub"), 3, 0, 0); }
        fn String_sup(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref { fs_require_call(meta); return fs_string_create_html(this, arguments, data!("sup"), 3, 0, 0); }

        fn Array_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let count: i32 = len!(arguments);
            // Array performs GetPrototypeFromConstructor before validating a
            // single numeric length, and uses that same result for allocation.
            let prototype: anyref = global_array_prototype;
            if is_new_target(meta) { prototype = fs_binary_prototype(meta, global_array_prototype); }
            // Only a single Number argument denotes a length. Other single
            // values and every multi-argument call denote actual elements.
            if count == 1 {
                if ref_test!(arguments[0], Number) {
                    let length: f64 = (arguments[0] as Number).value;
                    let max_length: f64 = 4294967295.0;
                    if length != length || length < 0.0 || length > max_length || length != trunc!(length) {
                        throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid array length")));
                    }
                    let result: Array = create_array(length as i32);
                    if is_new_target(meta) { result.own_prototype = prototype; }
                    return result;
                }
            }
            let result: Array = create_array(count);
            array_copy(AnyrefArray, JSArgs, result.array, 0, arguments, 0, count);
            if is_new_target(meta) { result.own_prototype = prototype; }
            return result;
        }

        fn fs_box_string(str: String) -> Object {
            let obj: Object = create_object();
            obj.own_prototype = global_string_prototype;
            obj.value = str;
            return obj;
        }

        fn String_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            // An omitted value is the empty string; explicit undefined remains
            // an ordinary argument and converts to "undefined".
            if len!(arguments) == 0 {
                if is_new_target(meta) {
                    let result: Object = fs_box_string(create_empty_string());
                    result.own_prototype = fs_binary_prototype(meta, global_string_prototype);
                    return result;
                }
                return new_static_string(data!(""), 0);
            }
            let arg: anyref = first_argument_or_null(arguments);
            // String(symbol) uses SymbolDescriptiveString; construction and
            // ordinary abstract ToString continue to reject Symbols.
            if !is_new_target(meta) && ref_test!(arg, Symbol) {
                return fs_symbol_descriptive_string(arg as Symbol);
            }
            let str: String = ToString(arg);

            if is_new_target(meta) {
                let result: Object = fs_box_string(str);
                result.own_prototype = fs_binary_prototype(meta, global_string_prototype);
                return result;
            }

            return str;
        }

        fn is_new_target(meta: anyref) -> i32 {
            if ref_test!(meta, null) {
                return 0;
            }

            return !ref_test!((meta as FunctionMetadata).new_target, null);
        }

        fn fs_register_promise_shim_constructor(constructor: Function) {
            fs_promise_shim_constructor = constructor;
        }

        fn fs_is_promise_shim(constructor: Function) -> i32 {
            if ref_test!(fs_promise_shim_constructor, null) { return 0; }
            return constructor == fs_promise_shim_constructor as Function;
        }

        fn fs_is_promise_object(value: anyref) -> i32 {
            if !ref_test!(value, Object) { return 0; }
            let marker: anyref = (value as Object).value;
            if !ref_test!(marker, Object) { return 0; }
            if ref_test!(promise_prototype, null) { return 0; }
            return ((marker as Object) == (promise_prototype as Object)) as i32;
        }

        fn fs_mark_promise_object(value: anyref) {
            if !ref_test!(value, Object) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Promise receiver is not an object")));
            }
            let marker: Object = promise_prototype as Object;
            (value as Object).value = marker;
        }

        // BoundFunction [[Construct]] prepends its arguments before forwarding.
        // Nested inner wrappers run later and prepend ahead of outer arguments,
        // so retain the last nonempty list while walking outer-to-inner.
        fn fs_first_bound_argument(function: Function, arguments: JSArgs) -> anyref {
            let target: Function = function;
            let first: anyref = null;
            let found: i32 = 0;
            while target.builtin & 16 != 0 {
                let entries: EntriesArray = target.scope.entries;
                let bound: BoundFunctionRecord = entries[0] as BoundFunctionRecord;
                let bound_arguments: JSArgs = bound.bound_arguments;
                if len!(bound_arguments) > 0 {
                    first = bound_arguments[0];
                    found = 1;
                }
                target = bound.target;
            }
            if found != 0 { return first; }
            if len!(arguments) > 0 { return arguments[0]; }
            return null;
        }

        fn fs_box_number_object(value: Number, prototype: anyref) -> Object {
            let obj: Object = create_object();
            obj.own_prototype = prototype;
            obj.value = value;
            return obj;
        }

        fn Number_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let arg: anyref = first_argument_or_null(arguments);
            let primitive: anyref = ToPrimitive(arg, TO_PRIMITIVE_NUMBER);
            let num: anyref;
            if len!(arguments) == 0 { num = new_number(0); }
            else if ref_test!(primitive, BigInt) { num = fs_bigint_number(primitive as BigInt); }
            else { num = ToNumber(primitive); }

            if is_new_target(meta) {
                return fs_box_number_object(num as Number, fs_binary_prototype(meta, global_number_prototype));
            }

            return num;
        }

        fn BigInt_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            // TODO: Handle calling this as a constructor
            let arg: anyref = first_argument_or_null(arguments);
            // BigInt first uses the number hint; wrapper overrides and abrupt
            // coercion must be observed before converting the primitive.
            return ToBigInt(ToPrimitive(arg, TO_PRIMITIVE_NUMBER));
        }

        fn fs_box_boolean(value: anyref, prototype: anyref) -> Object {
            let obj: Object = create_object();
            obj.own_prototype = prototype;
            obj.value = value;
            return obj;
        }

        fn Boolean_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let value: anyref = ToBoolean(first_argument_or_null(arguments));
            if is_new_target(meta) {
                let prototype: anyref = fs_binary_prototype(meta, global_boolean_prototype);
                return fs_box_boolean(value, prototype);
            }
            return value;
        }

        fn Symbol_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            if is_new_target(meta) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Symbol is not a constructor")));
            }
            let arg: anyref = first_argument_or_null(arguments);
            let description: Nullable<String> = null;
            if !ref_test!(arg, null) { description = ToString(arg); }
            return Symbol { identity: 0, description: description };
        }

        // A per-agent global registry: immutable symbol descriptions are the
        // keys, so both lookup directions share one open-addressed table.
        // Keys and symbols remain rooted for the lifetime of the instance.
        fn fs_symbol_registry_hash(key: anyref) -> i32 {
            let hash: i32 = -2128831035;
            let i: i32 = 0;
            let length: i32 = fs_regex_string_length(key);
            while i < length {
                hash = (hash ^ fs_regex_string_code(key, i)) * 16777619;
                i += 1;
            }
            return hash;
        }

        fn fs_symbol_registry_key_equal(existing: String, key: anyref) -> i32 {
            if ref_test!(key, String) { return are_strings_eq(existing, key as String); }
            if existing.length != fs_regex_string_length(key) { return 0; }
            let i: i32 = 0;
            let data: I32Array = existing.data;
            while i < existing.length {
                if data[i] != fs_regex_string_code(key, i) { return 0; }
                i += 1;
            }
            return 1;
        }

        fn fs_symbol_registry_slot(entries: SymbolsMapEntries, key: anyref) -> i32 {
            let mask: i32 = len!(entries) - 1;
            let slot: i32 = fs_symbol_registry_hash(key) & mask;
            while !ref_test!(entries[slot], null) {
                let candidate: Symbol = entries[slot] as Symbol;
                if fs_symbol_registry_key_equal(candidate.description as String, key) { return slot; }
                slot = (slot + 1) & mask;
            }
            return slot;
        }

        fn Symbol_for(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let input: anyref = first_argument_or_null(arguments);
            let key: anyref = input;
            if !ref_test!(input, String) && !ref_test!(input, StaticString) { key = ToString(input); }
            let entries: SymbolsMapEntries = symbols.entries;
            if len!(entries) != 0 {
                let slot: i32 = fs_symbol_registry_slot(entries, key);
                if !ref_test!(entries[slot], null) { return entries[slot]; }
            }
            if len!(entries) == 0 || (symbols.length as i64) * (4 as i64) >= (len!(entries) as i64) * (3 as i64) {
                let capacity: i32 = 16;
                if len!(entries) != 0 {
                    if len!(entries) >= 1073741824 {
                        throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Symbol registry too large")));
                    }
                    capacity = len!(entries) * 2;
                }
                let grown: SymbolsMapEntries = [null; capacity];
                let i: i32 = 0;
                while i < len!(entries) {
                    if !ref_test!(entries[i], null) {
                        let symbol: Symbol = entries[i] as Symbol;
                        grown[fs_symbol_registry_slot(grown, symbol.description as String)] = symbol;
                    }
                    i += 1;
                }
                entries = grown;
                symbols.entries = grown;
            }
            let symbol: Symbol = Symbol { identity: 0, description: ToString(key) };
            entries[fs_symbol_registry_slot(entries, key)] = symbol;
            symbols.length = symbols.length + 1;
            return symbol;
        }

        fn Symbol_keyFor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: anyref = first_argument_or_null(arguments);
            if !ref_test!(value, Symbol) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Symbol.keyFor requires a symbol")));
            }
            let symbol: Symbol = value as Symbol;
            let entries: SymbolsMapEntries = symbols.entries;
            if len!(entries) == 0 || ref_test!(symbol.description, null) { return null; }
            let key: String = symbol.description as String;
            let slot: i32 = fs_symbol_registry_slot(entries, key);
            if !ref_test!(entries[slot], null) {
                if entries[slot] as Symbol == symbol { return key; }
            }
            return null;
        }

        fn Object_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let value: anyref = first_argument_or_null(arguments);

            if is_null_or_undefined(value) {
                return create_object();
            } else if is_object(value) {
                return value;
            } else {
                return ToObject(value);
            }

            return create_object();
        }

        // Error.prototype.toString is generic over objects. Convert name before
        // reading message, preserving getter and conversion side effects.
        fn Error_toString(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            if !is_object(this) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Error.prototype.toString requires an object")));
            }
            let name_value: anyref = get_property_value(this, data!("name"));
            let name: anyref;
            if ref_test!(name_value, null) { name = new_static_string(data!("Error"), 5); }
            else { name = ToString(name_value); }
            let message_value: anyref = get_property_value(this, data!("message"));
            let message: anyref;
            if ref_test!(message_value, null) { message = new_static_string(data!(""), 0); }
            else { message = ToString(message_value); }
            let name_length: i32 = fs_regex_string_length(name);
            let message_length: i32 = fs_regex_string_length(message);
            if name_length == 0 { return message; }
            if message_length == 0 { return name; }
            if name_length > 2147483647 - 2 - message_length {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("String too long")));
            }
            let length: i32 = name_length + 2 + message_length;
            let result: I32Array = [0; length];
            let i: i32 = 0;
            while i < name_length { result[i] = fs_regex_string_code(name, i); i += 1; }
            result[name_length] = 58;
            result[name_length + 1] = 32;
            i = 0;
            while i < message_length { result[name_length + 2 + i] = fs_regex_string_code(message, i); i += 1; }
            return String { data: result, length: length };
        }

        fn Error_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_native_error(this, arguments, meta, fs_error_prototype as Object);
        }

        fn fs_is_error(value: anyref) -> i32 {
            if !ref_test!(value, Object) { return 0; }
            if ref_test!(fs_error_data_marker, null) { return 0; }
            let stored: anyref = (value as Object).value;
            if !ref_test!(stored, Object) { return 0; }
            return ((stored as Object) == (fs_error_data_marker as Object)) as i32;
        }

        fn Error_isError(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: anyref = first_argument_or_null(arguments);
            return new_boolean(fs_is_error(value));
        }

        // InstallErrorCause is shared by Error and the NativeError
        // constructors. HasProperty precedes Get, so inherited causes work
        // and an explicitly present `cause: undefined` still creates a slot.
        fn fs_install_error_cause(error: anyref, arguments: JSArgs, options_index: i32) {
            if len!(arguments) <= options_index { return; }
            let options: anyref = arguments[options_index];
            if is_object(options) {
                if fs_has_property_key(options, fs_error_cause_key as String) {
                    let cause: anyref = get_property_value(options, data!("cause"));
                    set_property(error, data!("cause"), Property {
                        value: cause,
                        flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                        key: 0
                    });
                }
            }
        }

        fn ReferenceError_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_native_error(this, arguments, meta, fs_reference_error_prototype as Object);
        }

        fn TypeError_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_native_error(this, arguments, meta, fs_type_error_prototype as Object);
        }

        fn RangeError_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_native_error(this, arguments, meta, fs_range_error_prototype as Object);
        }

        fn SyntaxError_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_native_error(this, arguments, meta, fs_syntax_error_prototype as Object);
        }

        // NativeError constructors return a fresh intrinsic error object when
        // called as functions and preserve the already allocated receiver on
        // [[Construct]], including a subclass's newTarget-derived prototype.
        fn fs_native_error(this: anyref, arguments: JSArgs, meta: anyref, prototype: Object) -> anyref {
            let error: anyref;
            if is_new_target(meta) {
                error = this;
            } else {
                let object: Object = create_object();
                object.own_prototype = prototype;
                error = object;
            }
            if ref_test!(error, Object) { (error as Object).value = fs_error_data_marker as Object; }
            if len!(arguments) > 0 {
                let message: anyref = arguments[0];
                if !ref_test!(message, null) {
                    set_property(error, data!("message"), Property {
                        value: ToString(message),
                        flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                        key: 0
                    });
                }
            }
            fs_install_error_cause(error, arguments, 1);
            return error;
        }

        fn EvalError_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_native_error(this, arguments, meta, fs_eval_error_prototype as Object);
        }

        fn URIError_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_native_error(this, arguments, meta, fs_uri_error_prototype as Object);
        }

        // IterableToList deliberately propagates failures from next, done, or
        // value access without IteratorClose. The result array grows geometrically
        // through array_set_length, avoiding a temporary list and a second copy.
        fn AggregateError_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let error: anyref;
            if is_new_target(meta) {
                error = this;
            } else {
                let object: Object = create_object();
                object.own_prototype = fs_aggregate_error_prototype as Object;
                error = object;
            }
            if ref_test!(error, Object) { (error as Object).value = fs_error_data_marker as Object; }

            if len!(arguments) > 1 {
                let message: anyref = arguments[1];
                if !ref_test!(message, null) {
                    set_property(error, data!("message"), Property {
                        value: ToString(message),
                        flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                        key: 0
                    });
                }
            }

            // InstallErrorCause runs before GetIterator.
            fs_install_error_cause(error, arguments, 2);

            let errors: anyref = first_argument_or_null(arguments);
            let iterator: anyref = get_iterator(errors);
            let next: anyref = get_iterator_next_method(iterator);
            let errors_list: Array = create_array(0);
            let mut done: i32 = 0;
            while !done {
                let step: anyref = get_iterator_next(iterator, next);
                if is_iterator_done(step) {
                    done = 1;
                } else {
                    let value: anyref = get_iterator_result_value(step);
                    let length: i32 = errors_list.length;
                    if length >= 2147483646 {
                        throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid array length")));
                    }
                    array_set_length(errors_list, length + 1);
                    let elements: AnyrefArray = errors_list.array;
                    elements[length] = value;
                }
            }
            set_property(error, data!("errors"), Property {
                value: errors_list,
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            return error;
        }

        // SuppressedError follows Error's callable and constructable behavior,
        // while its receiver has the default prototype specific to this
        // constructor. The construct path's receiver was created from
        // newTarget.prototype exactly once by Reflect.construct / [[Construct]].
        fn SuppressedError_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let error: anyref;
            if is_new_target(meta) {
                error = this;
            } else {
                let object: Object = create_object();
                object.own_prototype = fs_suppressed_error_prototype as Object;
                error = object;
            }
            if ref_test!(error, Object) { (error as Object).value = fs_error_data_marker as Object; }

            if len!(arguments) > 2 {
                let message: anyref = arguments[2];
                if !ref_test!(message, null) {
                    set_property(error, data!("message"), Property {
                        value: ToString(message),
                        flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                        key: 0
                    });
                }
            }

            set_property(error, data!("error"), Property {
                value: first_argument_or_null(arguments),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            set_property(error, data!("suppressed"), Property {
                value: second_argument_or_null(arguments),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            return error;
        }

        fn fs_disposable_stack_record(receiver: anyref) -> DisposableStackRecord {
            // Compiler-generated resource scopes keep the record directly as
            // an internal Wasm reference. User-visible DisposableStack
            // instances still pass through the ordinary object-brand check.
            if ref_test!(receiver, DisposableStackRecord) {
                return receiver as DisposableStackRecord;
            }
            if !ref_test!(receiver, Object) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("DisposableStack method called on incompatible receiver")));
            }
            let value: anyref = (receiver as Object).value;
            if !ref_test!(value, DisposableStackRecord) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("DisposableStack method called on incompatible receiver")));
            }
            return value as DisposableStackRecord;
        }

        fn fs_disposable_stack_push(state: DisposableStackRecord, method: Function, value: anyref, kind: i32) {
            let previous: anyref = state.resources;
            state.resources = DisposableResource {
                method: method,
                value: value,
                kind: kind,
                next: previous,
            };
        }

        fn fs_async_disposable_stack_record(receiver: anyref) -> AsyncDisposableStackRecord {
            if !ref_test!(receiver, Object) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("AsyncDisposableStack method called on incompatible receiver")));
            }
            let value: anyref = (receiver as Object).value;
            if !ref_test!(value, AsyncDisposableStackRecord) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("AsyncDisposableStack method called on incompatible receiver")));
            }
            return value as AsyncDisposableStackRecord;
        }

        fn fs_async_stack_init(receiver: anyref) {
            if !ref_test!(receiver, Object) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("AsyncDisposableStack constructor requires an object")));
            }
            (receiver as Object).value = AsyncDisposableStackRecord {
                disposed: 0,
                resources: null,
                flags: 0,
            };
        }

        fn fs_async_stack_setup(constructor_value: anyref) {
            if !ref_test!(constructor_value, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid AsyncDisposableStack constructor")));
            }
            let constructor: Function = constructor_value as Function;
            let prototype: anyref = get_property_value(constructor, data!("prototype"));
            if !ref_test!(prototype, Object) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid AsyncDisposableStack prototype")));
            }
            fs_async_disposable_stack_constructor = constructor;
            global_async_disposable_stack_prototype = prototype as Object;
            set_property(global_this, data!("AsyncDisposableStack"), Property {
                value: constructor,
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0,
            });
        }

        fn fs_async_stack_validate_active(receiver: anyref) {
            let state: AsyncDisposableStackRecord = fs_async_disposable_stack_record(receiver);
            if state.disposed != 0 {
                throw!(JSException, create_error(data!("ReferenceError"), create_string_from_array("AsyncDisposableStack is already disposed")));
            }
        }

        fn fs_async_stack_mark_needs_await(receiver: anyref) {
            let state: AsyncDisposableStackRecord = fs_async_disposable_stack_record(receiver);
            // The guest method performs its active check before reaching here.
            // Keep this helper harmless if used after disposal nonetheless.
            if state.disposed != 0 { return; }
            state.flags = state.flags | 1;
        }

        fn fs_async_stack_take_needs_await(receiver: anyref) -> i32 {
            let state: AsyncDisposableStackRecord = fs_async_disposable_stack_record(receiver);
            let needs_await: i32 = state.flags & 1;
            state.flags = state.flags & -2;
            return needs_await;
        }

        fn fs_async_stack_disposed(receiver: anyref) -> anyref {
            let state: AsyncDisposableStackRecord = fs_async_disposable_stack_record(receiver);
            return new_boolean(state.disposed != 0);
        }

        fn fs_async_stack_push(receiver: anyref, method: anyref, value: anyref, kind_value: anyref) {
            let state: AsyncDisposableStackRecord = fs_async_disposable_stack_record(receiver);
            // `use` calls user code while looking up the disposal method. That
            // getter can dispose the stack reentrantly after the guest-side
            // active check. Match AddDisposableResource's observable result:
            // return the resource, but do not retain it on the completed stack.
            if state.disposed != 0 { return; }
            if !ref_test!(method, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("AsyncDisposableStack disposer must be callable")));
            }
            let previous: anyref = state.resources;
            state.resources = AsyncDisposableResource {
                method: method,
                value: value,
                kind: ToInt32(kind_value),
                next: previous,
            };
        }

        fn fs_async_stack_begin(receiver: anyref) -> anyref {
            let state: AsyncDisposableStackRecord = fs_async_disposable_stack_record(receiver);
            if state.disposed != 0 { return null; }
            state.disposed = 1;
            let resources: anyref = state.resources;
            state.resources = null;
            return resources;
        }

        fn fs_async_resource_next(value: anyref) -> anyref {
            if !ref_test!(value, AsyncDisposableResource) { return null; }
            let resource: AsyncDisposableResource = value as AsyncDisposableResource;
            let next: anyref = resource.next;
            resource.next = null;
            return next;
        }

        fn fs_async_resource_is_sync(value: anyref) -> i32 {
            if !ref_test!(value, AsyncDisposableResource) { return 0; }
            return ((value as AsyncDisposableResource).kind == 3) as i32;
        }

        fn fs_async_resource_call(value: anyref) -> anyref {
            if !ref_test!(value, AsyncDisposableResource) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid AsyncDisposableStack resource")));
            }
            let resource: AsyncDisposableResource = value as AsyncDisposableResource;
            let method: anyref = resource.method;
            let receiver: anyref = resource.value;
            let kind: i32 = resource.kind;
            resource.method = null;
            resource.value = null;
            if kind == 0 || kind == 3 {
                let ignored_result: anyref = call_function(method, receiver, [], null);
                if kind == 3 { return null; }
                return ignored_result;
            }
            if kind == 1 {
                return fs_call_explicit(method as Function, null, create_arguments_1(receiver), null);
            }
            return fs_call_explicit(method as Function, null, [], null);
        }

        fn fs_async_stack_move(receiver: anyref, destination: anyref) {
            let source_state: AsyncDisposableStackRecord = fs_async_disposable_stack_record(receiver);
            if source_state.disposed != 0 {
                throw!(JSException, create_error(data!("ReferenceError"), create_string_from_array("AsyncDisposableStack is already disposed")));
            }
            let destination_state: AsyncDisposableStackRecord = fs_async_disposable_stack_record(destination);
            if destination_state.disposed != 0 || !ref_test!(destination_state.resources, null) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid AsyncDisposableStack move target")));
            }
            destination_state.resources = source_state.resources;
            destination_state.flags = source_state.flags;
            source_state.resources = null;
            source_state.flags = 0;
            source_state.disposed = 1;
        }

        fn fs_new_disposable_stack(prototype: anyref) -> Object {
            let stack: Object = create_object();
            stack.own_prototype = prototype;
            stack.value = DisposableStackRecord { disposed: 0, resources: null };
            return stack;
        }

        fn DisposableStack_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            if !is_new_target(meta) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("DisposableStack requires new")));
            }
            let prototype: anyref = fs_binary_prototype(meta, global_disposable_stack_prototype);
            return fs_new_disposable_stack(prototype);
        }

        fn DisposableStack_disposed(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let state: DisposableStackRecord = fs_disposable_stack_record(this);
            return new_boolean(state.disposed != 0);
        }

        fn DisposableStack_use(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let state: DisposableStackRecord = fs_disposable_stack_record(this);
            if state.disposed != 0 {
                throw!(JSException, create_error(data!("ReferenceError"), create_string_from_array("DisposableStack is already disposed")));
            }
            let value: anyref = first_argument_or_null(arguments);
            if is_null_or_undefined(value) { return value; }
            if !is_object(value) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("DisposableStack.use requires an object")));
            }
            let method: anyref = get_property_value_sym(value, symbol_dispose as Symbol);
            if !ref_test!(method, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Object is not disposable")));
            }
            fs_disposable_stack_push(state, method as Function, value, 0);
            return value;
        }

        fn DisposableStack_adopt(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let state: DisposableStackRecord = fs_disposable_stack_record(this);
            if state.disposed != 0 {
                throw!(JSException, create_error(data!("ReferenceError"), create_string_from_array("DisposableStack is already disposed")));
            }
            let method: anyref = second_argument_or_null(arguments);
            if !ref_test!(method, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("onDispose must be callable")));
            }
            fs_disposable_stack_push(state, method as Function, first_argument_or_null(arguments), 1);
            return first_argument_or_null(arguments);
        }

        fn DisposableStack_defer(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let state: DisposableStackRecord = fs_disposable_stack_record(this);
            if state.disposed != 0 {
                throw!(JSException, create_error(data!("ReferenceError"), create_string_from_array("DisposableStack is already disposed")));
            }
            let method: anyref = first_argument_or_null(arguments);
            if !ref_test!(method, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("onDispose must be callable")));
            }
            fs_disposable_stack_push(state, method as Function, null, 2);
            return null;
        }

        fn DisposableStack_dispose(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            fs_dispose_resources(this, 0, null);
            return null;
        }

        fn DisposableStack_move(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let state: DisposableStackRecord = fs_disposable_stack_record(this);
            if state.disposed != 0 {
                throw!(JSException, create_error(data!("ReferenceError"), create_string_from_array("DisposableStack is already disposed")));
            }
            let moved_resources: anyref = state.resources;
            let moved: Object = fs_new_disposable_stack(global_disposable_stack_prototype);
            state.resources = null;
            state.disposed = 1;
            let moved_state: DisposableStackRecord = moved.value as DisposableStackRecord;
            moved_state.resources = moved_resources;
            return moved;
        }

        fn setup_disposable_stack() {
            let constructor: Function = fs_named_builtin(
                new_function(global_scope as Scope, DisposableStack_constructor, null),
                data!("DisposableStack"), 0,
            );
            constructor.builtin = constructor.builtin & -3;
            let prototype: Object = create_object();
            prototype.own_prototype = global_object_prototype as Object;
            global_disposable_stack_prototype = prototype;
            fs_disposable_stack_constructor = constructor;
            set_property(prototype, data!("constructor"), Property {
                value: constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(constructor, data!("prototype"), create_bare_property(prototype));
            set_property(prototype, data!("use"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, DisposableStack_use, null), data!("use"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(prototype, data!("adopt"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, DisposableStack_adopt, null), data!("adopt"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(prototype, data!("defer"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, DisposableStack_defer, null), data!("defer"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            let dispose: Function = fs_named_builtin(
                new_function(global_scope as Scope, DisposableStack_dispose, null), data!("dispose"), 0,
            );
            set_property(prototype, data!("dispose"), Property {
                value: dispose, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property_sym(prototype, symbol_dispose as Symbol, Property {
                value: dispose, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(prototype, data!("move"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, DisposableStack_move, null), data!("move"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            fs_binary_getter(prototype, data!("disposed"), fs_named_builtin(
                new_function(global_scope as Scope, DisposableStack_disposed, null), data!("get disposed"), 0,
            ));
            set_property_sym(prototype, symbol_to_string_tag as Symbol, Property {
                value: new_static_string(data!("DisposableStack"), 15), flags: PROPERTY_CONFIGURABLE, key: 0
            });
            declare_variable(global_scope as Scope, data!("DisposableStack"), constructor, VARIABLE_CONST);
        }

        fn Math_fround(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let number: Number = ToNumber(first_argument_or_null(arguments));
            let value: f64 = number.value;
            let single: f32 = value as f32;
            let result: f64 = single as f64;
            if result == value || value != value { return number; }
            return new_number(result);
        }

        fn Math_imul(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let first: i32 = ToInt32(first_argument_or_null(arguments));
            let second: i32 = ToInt32(second_argument_or_null(arguments));
            let product: i32 = first * second;
            return new_number(product as f64);
        }

        fn Math_clz32(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let bits: i32 = ToInt32(first_argument_or_null(arguments));
            if bits == 0 { return new_number(32 as f64); }
            let count: i32 = 0;
            if (bits & (-65536 as i32)) == 0 { count += 16; bits = bits << 16; }
            if (bits & (-16777216 as i32)) == 0 { count += 8; bits = bits << 8; }
            if (bits & (-268435456 as i32)) == 0 { count += 4; bits = bits << 4; }
            if (bits & (-1073741824 as i32)) == 0 { count += 2; bits = bits << 2; }
            if bits >= 0 { count += 1; }
            return new_number(count as f64);
        }

        fn Math_abs(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let number: Number = ToNumber(first_argument_or_null(arguments));
            let value: f64 = number.value;
            if value < (0 as f64) { return new_number((0 as f64) - value); }
            if value == (0 as f64) && ((1 as f64) / value) < (0 as f64) {
                return new_number(0 as f64);
            }
            return number;
        }

        fn Math_sign(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let number: Number = ToNumber(first_argument_or_null(arguments));
            let value: f64 = number.value;
            if value != value || value == (0 as f64) { return number; }
            if value < (0 as f64) { return new_number(-1 as f64); }
            return new_number(1 as f64);
        }

        fn Math_ceil(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let number: Number = ToNumber(first_argument_or_null(arguments));
            let value: f64 = number.value;
            let negated: f64 = -value;
            let rounded: f64 = floor!(negated);
            let result: f64 = -rounded;
            if result == value || value != value { return number; }
            return new_number(result);
        }

        fn Math_floor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            let number: Number = ToNumber(target);
            let value: f64 = number.value;
            let result: f64 = floor!(value);
            if result == value || value != value { return number; }
            return new_number(result);
        }

        fn Math_trunc(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let target: anyref = first_argument_or_null(arguments);
            let number: Number = ToNumber(target);
            let value: f64 = number.value;
            let result: f64 = trunc!(value);
            if result == value || value != value { return number; }
            return new_number(result);
        }

        fn Math_round(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let number: Number = ToNumber(first_argument_or_null(arguments));
            let value: f64 = number.value;
            let lower: f64 = floor!(value);
            // Preserve infinities, NaN, integral values, and the sign of zero.
            if (value != value) || (value == lower) {
                return number;
            }
            if (value < (0 as f64)) && (value >= (-0.5 as f64)) {
                return new_number(-0.0 as f64);
            }
            // Adding 0.5 first can round prematurely near a half or at 2^52.
            if value - lower < (0.5 as f64) {
                return new_number(lower);
            }
            return new_number(lower + (1 as f64));
        }

        fn Function_prototype_call(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            if ref_test!(meta, FunctionMetadata) {
                if !ref_test!((meta as FunctionMetadata).new_target, null) {
                    throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Function.prototype is not a constructor")));
                }
            }
            return null;
        }

        fn Function_prototype_has_instance(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return fs_ordinary_has_instance(first_argument_or_null(arguments), this);
        }

        fn Function_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            // Dynamic source compilation is intentionally not implemented by the
            // AOT runtime. Do not pretend to execute source or return a stub.
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Dynamic Function construction is not supported")));
            return null;
        }

        fn create_function_prototype() -> Function {
            let object: Function = global_function_prototype as Function;

            set_property(object, data!("toString"),
                create_property_function(global_scope as Scope, Function_toString, null));

            set_property(object, data!("call"),
                create_property_function(global_scope as Scope, Function_call, null));

            set_property(object, data!("bind"),
                create_property_function(global_scope as Scope, Function_bind, null));
            let apply_property: Property = create_property_function(global_scope as Scope, Function_apply, null);
            fs_builtin_apply = apply_property.value as Function;
            set_property(object, data!("apply"), apply_property);

            return object;
        }

        fn install_function_has_instance() {
            let has_instance: Function = fs_named_builtin(
                new_function(global_scope as Scope, Function_prototype_has_instance, null),
                data!("[Symbol.hasInstance]"),
                1,
            );
            fs_function_has_instance = has_instance;
            set_property_sym(global_function_prototype as Function, symbol_has_instance as Symbol, create_bare_property(has_instance));
        }

        fn fs_forward_apply(method: anyref, target: anyref, this_arg: anyref, source: JSArgs) -> anyref {
            if ref_test!(method, Function) {
                let function: Function = method as Function;
                if function == fs_builtin_apply as Function {
                    if !ref_test!(target, Function) {
                        throw!(JSException, create_error(data!("TypeError"), create_string_from_array("apply target is not callable")));
                    }
                    let length: i32 = len!(source);
                    if length > 65536 {
                        throw!(JSException, create_error(data!("RangeError"), create_string_from_array("apply supports at most 65536 arguments")));
                    }
                    // Keep one independent flat buffer: a caller may reuse its
                    // input buffer, or a suspended callee may retain this one.
                    let forwarded: JSArgs = [null; length];
                    array_copy(JSArgs, JSArgs, forwarded, 0, source, 0, length);
                    return fs_call_explicit(target as Function, this_arg, forwarded, null);
                }
            }
            // An overridden or getter-provided method receives a real arguments
            // object and the original receiver, including observable mutations
            // or escape of that object. No speculative value caches are used.
            let object: ArgumentsObject = fs_arguments_object(source, 1);
            return call_function(method, target, create_arguments_2(this_arg, object), null);
        }

        // Promise.try consumes the tail of its private arguments snapshot and
        // calls the callback with the exact undefined receiver. Avoid building
        // a second guest Array and consulting mutable Function.prototype.apply.
        fn fs_promise_try_call(callback: anyref, this_value: anyref, argument_list: anyref) -> anyref {
            if !ref_test!(callback, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Promise.try callback must be callable")));
            }
            if !ref_test!(argument_list, ArgumentsObject) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid Promise.try arguments")));
            }
            let source: JSArgs = (argument_list as ArgumentsObject).values as JSArgs;
            let total: i32 = len!(source);
            if total == 0 {
                let empty: JSArgs = [null; 0];
                return fs_call_explicit(callback as Function, this_value, empty, null);
            }
            let count: i32 = total - 1;
            let forwarded: JSArgs = [null; count];
            if count != 0 { array_copy(JSArgs, JSArgs, forwarded, 0, source, 1, count); }
            return fs_call_explicit(callback as Function, this_value, forwarded, null);
        }

        fn fs_get_call_property(target: anyref, name: i32) -> anyref {
            return fs_read_named_property(target, name);
        }

        fn fs_get_computed_call_property(target: anyref, name: anyref) -> anyref {
            return get_property_or_array_value(target, name);
        }

        fn Function_apply(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            // Check callability before any observable access to the argument list.
            if !ref_test!(this, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("apply target is not callable")));
            }
            let new_this: anyref = first_argument_or_null(arguments);
            let source: anyref = second_argument_or_null(arguments);
            if is_null_or_undefined(source) {
                return call_function(this, new_this, create_arguments_0(), null);
            }
            if !is_object(source) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("apply arguments must be an object")));
            }

            // LengthOfArrayLike, with an explicit implementation limit. Keep the
            // normalized length unboxed and never cast an unchecked f64 to i32.
            // Reading length once also preserves changes made by indexed getters.
            let mut length: f64;
            if ref_test!(source, Array) { length = (source as Array).length as f64; }
            else {
                let mut length_value: anyref = get_property_value(source, data!("length"));
                if ref_test!(length_value, Number) { length = (length_value as Number).value; }
                else {
                    length_value = ToPrimitive(length_value, TO_PRIMITIVE_NUMBER);
                    if ref_test!(length_value, BigInt) {
                        throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot convert a BigInt length to a number")));
                    }
                    length = ToNumber(length_value).value;
                }
            }
            let mut size: i32 = 0;
            if length > 0.0 {
                length = trunc!(length);
                if length > 65536.0 {
                    throw!(JSException, create_error(data!("RangeError"), create_string_from_array("apply supports at most 65536 arguments")));
                }
                size = length as i32;
            }

            // CreateListFromArrayLike reads indexed properties, not @@iterator.
            // Build the call buffer directly, without a temporary JS Array,
            // property map, interner, or second element-buffer copy.
            let new_args: JSArgs = [null; size];
            let mut i: i32 = 0;
            while i < size {
                new_args[i] = fs_apply_get_index(source, i);
                i += 1;
            }
            return fs_call_explicit(this as Function, new_this, new_args, null);
        }

        fn fs_apply_get_index(target: anyref, index: i32) -> anyref {
            let mut current: anyref = target;
            let mut offset: i32;
            let name: String;
            let array: Array;
            let data: AnyrefArray;
            let value: anyref;
            let property: Nullable<Property>;
            // Dense array entries need no name conversion. A separate own
            // descriptor can override the backing cell, so check that first
            // on the general path. Holes must continue through the prototype.
            if ref_test!(target, Array) {
                array = target as Array;
                let empty_properties: i32 = 1;
                if !ref_test!(array.properties, null) {
                    empty_properties = (array.properties as PropertyMap).size == 0;
                }
                if empty_properties && index < array.length {
                    data = array.array;
                    value = data[index];
                    if !is_empty(value) { return value; }
                }
            }
            if fs_small_index_offset != 0 && index < 32 {
                offset = memory[fs_small_index_offset + index * 4];
            } else {
                name = NumberToString(new_number(index as f64), 10);
                offset = get_data_offset_str(name.data);
                if offset == 0 { current_string_lookup = name; }
            }
            while !is_null_or_undefined(current) {
                property = get_own_property(current, offset);
                if !ref_test!(property, null) {
                    return get_value_of_property(property, target);
                }
                if ref_test!(current, Array) {
                    array = current as Array;
                    if index < array.length {
                        data = array.array;
                        value = data[index];
                        if !is_empty(value) { return value; }
                    }
                }
                current = get_own_prototype(current);
            }
            return null;
        }

        fn Function_call(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            if !ref_test!(this, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("call target is not callable")));
            }
            let mut new_this: anyref = null;
            let mut rest: JSArgs = [null; 0];
            let args_length: i32 = len!(arguments);
            let mut i: i32 = 0;

            if args_length > 0 {
                new_this = arguments[0];
            }
            if args_length > 1 {
                rest = [null; args_length - 1];
                i = 1;
                while i < args_length {
                    rest[i - 1] = arguments[i];
                    i += 1;
                }
            }

            // fn call_function(func: anyref, this: anyref, arguments: JSArgs, meta:
            // Nullable<FunctionMetadata>) -> anyref {
            // TODO: tail call
            return fs_call_explicit(this as Function, new_this, rest, null);
        }

        fn BoundFunction_invoke(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let entries: EntriesArray = scope.entries;
            let bound: BoundFunctionRecord = entries[0] as BoundFunctionRecord;
            let bound_arguments: JSArgs = bound.bound_arguments;
            let count: i32 = len!(bound_arguments);
            let forwarded: JSArgs = arguments;
            if count != 0 {
                let length: i32 = len!(arguments);
                if count > 2147483647 - length { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Too many arguments"))); }
                forwarded = [null; count + length];
                array_copy(JSArgs, JSArgs, forwarded, 0, bound_arguments, 0, count);
                if length != 0 { array_copy(JSArgs, JSArgs, forwarded, count, arguments, 0, length); }
            }
            if is_new_target(meta) {
                let new_target: anyref = (meta as FunctionMetadata).new_target;
                let self_function: Function = bound.bound_function as Function;
                let target_function: Function = new_target as Function;
                if target_function == self_function { new_target = bound.target; }
                return fs_call_explicit(bound.target, this, forwarded, fs_create_function_metadata(new_target, bound.target));
            }
            return fs_call_explicit(bound.target, bound.bound_this, forwarded, null);
        }

        fn Function_bind(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            if !ref_test!(this, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("bind target is not callable")));
            }
            let target: Function = this as Function;
            let count: i32 = len!(arguments);
            let bound_count: i32 = 0;
            if count > 1 { bound_count = count - 1; }
            let bound_arguments: JSArgs = create_arguments_0();
            if bound_count != 0 {
                bound_arguments = [null; bound_count];
                array_copy(JSArgs, JSArgs, bound_arguments, 0, arguments, 1, bound_count);
            }
            let bound: BoundFunctionRecord = BoundFunctionRecord {
                target: target, bound_this: first_argument_or_null(arguments), bound_arguments: bound_arguments, bound_function: null,
            };
            let bound_scope: Scope = new_scope(null);
            bound_scope.entries = [bound; 1];
            let result: Function = new_function(bound_scope, BoundFunction_invoke, null);
            result.builtin = 1 | 8 | 16 | (target.builtin & 2);
            result.own_prototype = target.own_prototype;
            bound.bound_function = result;

            // SetFunctionLength reads an own length before Get(target, "name").
            let length: f64 = 0.0;
            let own_length: Nullable<Property> = get_own_property(target, data!("length"));
            if !ref_test!(own_length, null) {
                let value: anyref = get_value_of_property(own_length, target);
                if ref_test!(value, Number) {
                    let number: f64 = (value as Number).value;
                    if number > 0.0 {
                        if number == f64::INFINITY { length = number; }
                        else {
                            length = trunc!(number) - (bound_count as f64);
                            if length < 0.0 { length = 0.0; }
                        }
                    }
                }
            }
            let name_value: anyref = get_property_value(target, data!("name"));
            let name: String = create_string_from_array("");
            if ref_test!(name_value, String) || ref_test!(name_value, StaticString) { name = ToString(name_value); }
            let bound_name: String = add_strings(create_string_from_array("bound "), name);
            result.properties = create_propertymap();
            set_property(result, data!("length"), Property { value: new_number(length), flags: PROPERTY_CONFIGURABLE, key: 0 });
            set_property(result, data!("name"), Property { value: bound_name, flags: PROPERTY_CONFIGURABLE, key: 0 });
            return result;
        }

        fn Function_bind_simple(function: anyref, this: anyref) -> anyref {
            return Function_bind(global_scope as Scope, function, create_arguments_1(this), null);
        }

        fn Function_toString(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return new_static_string(data!("function () { [native code] }"), 29);
        }

        fn create_string_prototype() -> Object {
            let object: Object = create_object();
            // String.prototype is itself a String exotic object with [[StringData]] "".
            object.value = new_static_string(data!(""), 0);

            let iterator_prototype: Object = create_object();
            iterator_prototype.own_prototype = global_iterator_prototype;
            global_string_iterator_prototype = iterator_prototype;
            set_property(iterator_prototype, data!("next"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, StringIterator_next, null), data!("next"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property_sym(iterator_prototype, symbol_to_string_tag as Symbol, Property {
                value: new_static_string(data!("String Iterator"), 15), flags: PROPERTY_CONFIGURABLE, key: 0
            });
            set_property_sym(object, symbol_iterator as Symbol, Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_iterator, null), data!("[Symbol.iterator]"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("toString"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_toString, null), data!("toString"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            let trim: Function = fs_named_builtin(new_function(global_scope as Scope, String_trim, null), data!("trim"), 0);
            let trim_start: Function = fs_named_builtin(new_function(global_scope as Scope, String_trimStart, null), data!("trimStart"), 0);
            let trim_end: Function = fs_named_builtin(new_function(global_scope as Scope, String_trimEnd, null), data!("trimEnd"), 0);
            set_property(object, data!("trim"), Property { value: trim, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("trimStart"), Property { value: trim_start, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("trimEnd"), Property { value: trim_end, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("trimLeft"), Property { value: trim_start, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("trimRight"), Property { value: trim_end, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });

            set_property(object, data!("isWellFormed"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_isWellFormed, null), data!("isWellFormed"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("toWellFormed"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_toWellFormed, null), data!("toWellFormed"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("concat"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_concat, null), data!("concat"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("substring"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_substring, null), data!("substring"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("substr"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_substr, null), data!("substr"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("at"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_at, null), data!("at"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("codePointAt"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_codePointAt, null), data!("codePointAt"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("valueOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_valueOf, null), data!("valueOf"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("charAt"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_charAt, null), data!("charAt"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("charCodeAt"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_charCodeAt, null), data!("charCodeAt"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("slice"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_slice, null), data!("slice"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("indexOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_indexOf, null), data!("indexOf"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("lastIndexOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_lastIndexOf, null), data!("lastIndexOf"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("includes"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_includes, null), data!("includes"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("startsWith"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_startsWith, null), data!("startsWith"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("endsWith"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_endsWith, null), data!("endsWith"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("repeat"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_repeat, null), data!("repeat"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("padStart"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_padStart, null), data!("padStart"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("padEnd"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_padEnd, null), data!("padEnd"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("match"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_match, null), data!("match"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("replace"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_replace, null), data!("replace"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("replaceAll"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_replaceAll, null), data!("replaceAll"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("search"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_search, null), data!("search"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("split"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_split, null), data!("split"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("anchor"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_anchor, null), data!("anchor"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("big"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_big, null), data!("big"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("blink"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_blink, null), data!("blink"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("bold"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_bold, null), data!("bold"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("fixed"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_fixed, null), data!("fixed"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("fontcolor"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_fontcolor, null), data!("fontcolor"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("fontsize"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_fontsize, null), data!("fontsize"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("italics"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_italics, null), data!("italics"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("link"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_link, null), data!("link"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("small"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_small, null), data!("small"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("strike"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_strike, null), data!("strike"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("sub"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_sub, null), data!("sub"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(object, data!("sup"), Property { value: fs_named_builtin(new_function(global_scope as Scope, String_sup, null), data!("sup"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });

            return object;
        }

        // Temporary exact-literal fallback until a full RegExp engine exists.
        // Never silently interpret metacharacters as plain text. Indices and
        // comparisons use the runtime's UTF-16 code units directly.
        fn fs_regex_string_length(value: anyref) -> i32 {
            if ref_test!(value, StaticString) { return (value as StaticString).length; }
            return (value as String).length;
        }

        fn fs_regex_string_code(value: anyref, index: i32) -> i32 {
            if ref_test!(value, StaticString) {
                let literal: StaticString = value as StaticString;
                return memory::<u16>[literal.offset + index * 2];
            }
            let text: String = value as String;
            let data: I32Array = text.data;
            return data[index];
        }

        fn fs_search_is_regexp(value: anyref) -> i32 {
            if !is_object(value) { return 0; }
            let matcher: anyref = get_property_value_sym(value, symbol_match as Symbol);
            if !ref_test!(matcher, null) { return is_true(ToBoolean(matcher)); }
            // No [[RegExpMatcher]] object exists yet. Once implemented its
            // internal-slot check must be added here after the observable get.
            return 0;
        }

        fn fs_string_contains_at(text: anyref, search: anyref, start: i32, length: i32, checked: i32) -> i32 {
            let i: i32 = checked;
            while i < length {
                if fs_regex_string_code(text, start + i) != fs_regex_string_code(search, i) { return 0; }
                i += 1;
            }
            return 1;
        }

        // Modes: 0 = includes, 1 = startsWith, 2 = endsWith. Conversion and
        // @@match observation happen in specification order. Existing strings
        // remain in their original GC/static representation, avoiding copies.
        fn fs_string_predicate(this: anyref, arguments: JSArgs, mode: i32) -> anyref {
            if is_null_or_undefined(this) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid string receiver")));
            }
            let text: anyref = this;
            if !ref_test!(text, String) && !ref_test!(text, StaticString) { text = ToString(text); }
            let search: anyref = first_argument_or_null(arguments);
            if fs_search_is_regexp(search) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("RegExp search is not permitted")));
            }
            if !ref_test!(search, String) && !ref_test!(search, StaticString) { search = ToString(search); }
            let length: i32 = fs_regex_string_length(text);
            let search_length: i32 = fs_regex_string_length(search);
            let position: anyref = null;
            if len!(arguments) > 1 { position = arguments[1]; }
            let start: i32 = 0;
            if ref_test!(position, null) {
                if mode == 2 { start = length; }
            } else {
                let number: f64 = ToNumber(position).value;
                // Clamp before the trapping Wasm integer conversion. NaN and
                // negative values map to zero; positive infinity maps to len.
                if number != number || number <= 0.0 { start = 0; }
                else if number >= (length as f64) { start = length; }
                else { start = trunc!(number) as i32; }
            }
            if mode == 2 {
                if search_length > start { return new_boolean(0); }
                return new_boolean(fs_string_contains_at(text, search, start - search_length, search_length, 0));
            }
            if search_length > length - start { return new_boolean(0); }
            if mode == 1 { return new_boolean(fs_string_contains_at(text, search, start, search_length, 0)); }
            if search_length == 0 { return new_boolean(1); }
            let first: i32 = fs_regex_string_code(search, 0);
            let last: i32 = length - search_length;
            while start <= last {
                if fs_regex_string_code(text, start) == first {
                    if fs_string_contains_at(text, search, start, search_length, 1) { return new_boolean(1); }
                }
                start += 1;
            }
            return new_boolean(0);
        }

        fn String_indexOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let text: anyref = fs_indexed_string_receiver(this);
            let search: anyref = first_argument_or_null(arguments);
            if !ref_test!(search, String) && !ref_test!(search, StaticString) { search = ToString(search); }
            let length: i32 = fs_regex_string_length(text);
            let search_length: i32 = fs_regex_string_length(search);
            let position: anyref = null;
            if len!(arguments) > 1 { position = arguments[1]; }
            let start: i32 = fs_indexed_clamp(fs_indexed_integer(position), length);
            if search_length == 0 { return new_number(start as f64); }
            if search_length > length - start { return new_number(-1 as f64); }
            let last: i32 = length - search_length;
            let first: i32 = fs_regex_string_code(search, 0);
            while start <= last {
                if fs_regex_string_code(text, start) == first {
                    if fs_string_contains_at(text, search, start, search_length, 1) { return new_number(start as f64); }
                }
                start += 1;
            }
            return new_number(-1 as f64);
        }

        fn String_lastIndexOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let text: anyref = fs_indexed_string_receiver(this);
            let search: anyref = first_argument_or_null(arguments);
            if !ref_test!(search, String) && !ref_test!(search, StaticString) { search = ToString(search); }
            let length: i32 = fs_regex_string_length(text);
            let search_length: i32 = fs_regex_string_length(search);
            let position: anyref = null;
            if len!(arguments) > 1 { position = arguments[1]; }
            let start: i32 = length;
            if !ref_test!(position, null) {
                let number: f64 = ToNumber(position).value;
                // Unlike other position-taking string methods, NaN means +∞.
                if number == number { start = fs_indexed_clamp(trunc!(number), length); }
            }
            if search_length == 0 { return new_number(start as f64); }
            if search_length > length { return new_number(-1 as f64); }
            let last: i32 = length - search_length;
            if start > last { start = last; }
            let first: i32 = fs_regex_string_code(search, 0);
            while start >= 0 {
                if fs_regex_string_code(text, start) == first {
                    if fs_string_contains_at(text, search, start, search_length, 1) { return new_number(start as f64); }
                }
                start -= 1;
            }
            return new_number(-1 as f64);
        }

        fn String_includes(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_string_predicate(this, arguments, 0);
        }

        fn String_startsWith(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_string_predicate(this, arguments, 1);
        }

        fn String_endsWith(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_string_predicate(this, arguments, 2);
        }

        // String.length is represented as a signed i32. Check that limit
        // after required observable coercions and before allocating a result.
        fn fs_generated_string_limit() {
            throw!(JSException, create_error(data!("RangeError"), create_string_from_array("String result exceeds implementation limit")));
        }

        fn fs_string_copy_prefix(out: I32Array, offset: i32, value: anyref, length: i32) {
            if ref_test!(value, String) {
                let text: String = value as String;
                array_copy(I32Array, I32Array, out, offset, text.data, 0, length);
            } else {
                let i: i32 = 0;
                while i < length {
                    out[offset + i] = fs_regex_string_code(value, i);
                    i += 1;
                }
            }
        }

        fn fs_string_copy_range(out: I32Array, output_offset: i32, value: anyref, start: i32, length: i32) {
            if length == 0 { return; }
            if ref_test!(value, String) {
                let text: String = value as String;
                let text_data: I32Array = text.data;
                array_copy(I32Array, I32Array, out, output_offset, text_data, start, length);
                return;
            }
            let index: i32 = 0;
            while index < length {
                out[output_offset + index] = fs_regex_string_code(value, start + index);
                index += 1;
            }
        }

        fn fs_string_index_of(text: anyref, search: anyref, start: i32) -> i32 {
            let text_length: i32 = fs_regex_string_length(text);
            let search_length: i32 = fs_regex_string_length(search);
            if search_length > text_length - start { return -1; }
            if search_length == 0 { return start; }
            let index: i32 = start;
            let last: i32 = text_length - search_length;
            let first: i32 = fs_regex_string_code(search, 0);
            while index <= last {
                if fs_regex_string_code(text, index) == first {
                    if fs_string_contains_at(text, search, index, search_length, 1) { return index; }
                }
                index += 1;
            }
            return -1;
        }

        fn fs_string_replacement_length(input: anyref, replacement: anyref, match_start: i32, match_length: i32) -> i32 {
            let input_length: i32 = fs_regex_string_length(input);
            let replacement_length: i32 = fs_regex_string_length(replacement);
            let result_length: i32 = 0;
            let index: i32 = 0;
            while index < replacement_length {
                let current: i32 = fs_regex_string_code(replacement, index);
                let consumed: i32 = 0;
                if current == 36 && index + 1 < replacement_length {
                    let next: i32 = fs_regex_string_code(replacement, index + 1);
                    if next == 36 { result_length += 1; index += 2; consumed = 1; }
                    else if next == 38 { result_length += match_length; index += 2; consumed = 1; }
                    else if next == 96 { result_length += match_start; index += 2; consumed = 1; }
                    else if next == 39 { result_length += input_length - match_start - match_length; index += 2; consumed = 1; }
                }
                if consumed == 0 { result_length += 1; index += 1; }
            }
            return result_length;
        }

        fn fs_string_write_replacement(out: I32Array, output_offset: i32, input: anyref, replacement: anyref, match_start: i32, match_length: i32) -> i32 {
            let input_length: i32 = fs_regex_string_length(input);
            let replacement_length: i32 = fs_regex_string_length(replacement);
            let written: i32 = 0;
            let index: i32 = 0;
            while index < replacement_length {
                let current: i32 = fs_regex_string_code(replacement, index);
                let consumed: i32 = 0;
                if current == 36 && index + 1 < replacement_length {
                    let next: i32 = fs_regex_string_code(replacement, index + 1);
                    if next == 36 { out[output_offset + written] = 36; written += 1; index += 2; consumed = 1; }
                    else if next == 38 { fs_string_copy_range(out, output_offset + written, input, match_start, match_length); written += match_length; index += 2; consumed = 1; }
                    else if next == 96 { fs_string_copy_range(out, output_offset + written, input, 0, match_start); written += match_start; index += 2; consumed = 1; }
                    else if next == 39 {
                        let suffix_start: i32 = match_start + match_length;
                        let suffix_length: i32 = input_length - suffix_start;
                        fs_string_copy_range(out, output_offset + written, input, suffix_start, suffix_length);
                        written += suffix_length;
                        index += 2;
                        consumed = 1;
                    }
                }
                if consumed == 0 { out[output_offset + written] = current; written += 1; index += 1; }
            }
            return written;
        }

        fn String_replace(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            if is_null_or_undefined(this) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid string receiver")));
            }
            let search_value: anyref = first_argument_or_null(arguments);
            // Only object search values take part in @@replace dispatch. For
            // primitive values the algorithm proceeds directly to string
            // conversion, even if their boxed prototypes define the symbol.
            if is_object(search_value) {
                let replace_method: anyref = get_property_value_sym(search_value, symbol_replace as Symbol);
                if !is_null_or_undefined(replace_method) {
                    if !ref_test!(replace_method, Function) {
                        throw!(JSException, create_error(data!("TypeError"), create_string_from_array("String replace protocol method is not callable")));
                    }
                    return call_function(replace_method as Function, search_value, create_arguments_2(this, second_argument_or_null(arguments)), null);
                }
            }

            let input: anyref = ToString(this);
            let replacement_arg: anyref = second_argument_or_null(arguments);
            let replacement_function: i32 = ref_test!(replacement_arg, Function);
            let replacement_string: anyref = null;
            if !replacement_function { replacement_string = ToString(replacement_arg); }
            let search: anyref = ToString(search_value);
            let match_start: i32 = fs_string_index_of(input, search, 0);
            if match_start < 0 { return input; }
            let search_length: i32 = fs_regex_string_length(search);
            let replacement_length: i32 = 0;
            let functional_replacement: anyref = null;
            if replacement_function {
                let callback_args: JSArgs = create_arguments_3(search, new_number(match_start as f64), input);
                functional_replacement = ToString(fs_call_explicit(replacement_arg as Function, null, callback_args, null));
                replacement_length = fs_regex_string_length(functional_replacement);
            } else {
                replacement_length = fs_string_replacement_length(input, replacement_string, match_start, search_length);
            }
            let output_length: i64 = match_start as i64 + replacement_length as i64 +
                (fs_regex_string_length(input) - match_start - search_length) as i64;
            if output_length > 2147483647 as i64 { fs_generated_string_limit(); }
            let output: I32Array = [0; output_length as i32];
            fs_string_copy_range(output, 0, input, 0, match_start);
            let output_cursor: i32 = match_start;
            if replacement_function {
                fs_string_copy_range(output, output_cursor, functional_replacement, 0, replacement_length);
            } else {
                fs_string_write_replacement(output, output_cursor, input, replacement_string, match_start, search_length);
            }
            let suffix_start: i32 = match_start + search_length;
            let suffix_length: i32 = fs_regex_string_length(input) - suffix_start;
            fs_string_copy_range(output, output_cursor + replacement_length, input, suffix_start, suffix_length);
            return String { data: output, length: output_length as i32 };
        }

        fn String_replaceAll(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            if is_null_or_undefined(this) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid string receiver"))); }
            let search_value: anyref = first_argument_or_null(arguments);
            if is_object(search_value) {
                if fs_search_is_regexp(search_value) {
                    let flags_value: anyref = get_property_value(search_value, data!("flags"));
                    if is_null_or_undefined(flags_value) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("RegExp flags must be coercible to string"))); }
                    let flags: String = ToString(flags_value);
                    let flags_data: I32Array = flags.data;
                    let global: i32 = 0;
                    let flag_index: i32 = 0;
                    while flag_index < flags.length { if flags_data[flag_index] == 103 { global = 1; } flag_index += 1; }
                    if !global { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("String.prototype.replaceAll requires a global RegExp"))); }
                }
                let replace_method: anyref = get_property_value_sym(search_value, symbol_replace as Symbol);
                if !is_null_or_undefined(replace_method) {
                    if !ref_test!(replace_method, Function) { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("String replace protocol method is not callable"))); }
                    return call_function(replace_method as Function, search_value, create_arguments_2(this, second_argument_or_null(arguments)), null);
                }
            }

            let input: anyref = ToString(this);
            let search: anyref = ToString(search_value);
            let replacement_arg: anyref = second_argument_or_null(arguments);
            let replacement_function: i32 = ref_test!(replacement_arg, Function);
            let replacement_string: anyref = null;
            if !replacement_function { replacement_string = ToString(replacement_arg); }

            let input_length: i32 = fs_regex_string_length(input);
            let search_length: i32 = fs_regex_string_length(search);
            let match_count: i32 = 0;
            let next_search_index: i32 = 0;
            if search_length == 0 {
                if input_length == 2147483647 { fs_generated_string_limit(); }
                match_count = input_length + 1;
            } else {
                while next_search_index <= input_length - search_length {
                    let found: i32 = fs_string_index_of(input, search, next_search_index);
                    if found < 0 { break; }
                    match_count += 1;
                    next_search_index = found + search_length;
                }
            }
            if match_count == 0 { return input; }
            let matches: I32Array = fs_empty_i32_array;
            if search_length != 0 { matches = [0; match_count]; }
            next_search_index = 0;
            let match_index: i32 = 0;
            while match_index < match_count {
                if search_length != 0 {
                    let found: i32 = fs_string_index_of(input, search, next_search_index);
                    matches[match_index] = found;
                    next_search_index = found + search_length;
                }
                match_index += 1;
            }

            let functional_replacements: AnyrefArray = fs_empty_array_elements;
            if replacement_function {
                functional_replacements = [null; match_count];
                let callback_index: i32 = 0;
                while callback_index < match_count {
                    let match_position: i32 = callback_index;
                    if search_length != 0 { match_position = matches[callback_index]; }
                    let callback_args: JSArgs = create_arguments_3(search, new_number(match_position as f64), input);
                    // Preserve an actual undefined callback receiver. call_function
                    // treats null as its internal "use Function.this" sentinel.
                    let result: anyref = fs_call_explicit(replacement_arg as Function, null, callback_args, null);
                    functional_replacements[callback_index] = ToString(result);
                    callback_index += 1;
                }
            }

            let output_length: i64 = 0 as i64;
            let source_cursor: i32 = 0;
            let length_index: i32 = 0;
            while length_index < match_count {
                let match_position: i32 = length_index;
                if search_length != 0 { match_position = matches[length_index]; }
                output_length += (match_position - source_cursor) as i64;
                if replacement_function { output_length += fs_regex_string_length(functional_replacements[length_index]) as i64; }
                else { output_length += fs_string_replacement_length(input, replacement_string, match_position, search_length) as i64; }
                source_cursor = match_position + search_length;
                if output_length > (2147483647 as i64) { fs_generated_string_limit(); }
                length_index += 1;
            }
            output_length += (input_length - source_cursor) as i64;
            if output_length > (2147483647 as i64) { fs_generated_string_limit(); }
            let output: I32Array = [0; output_length as i32];
            let output_cursor: i32 = 0;
            source_cursor = 0;
            let write_index: i32 = 0;
            while write_index < match_count {
                let match_position: i32 = write_index;
                if search_length != 0 { match_position = matches[write_index]; }
                let prefix_length: i32 = match_position - source_cursor;
                fs_string_copy_range(output, output_cursor, input, source_cursor, prefix_length);
                output_cursor += prefix_length;
                if replacement_function {
                    let callback_replacement: anyref = functional_replacements[write_index];
                    let callback_length: i32 = fs_regex_string_length(callback_replacement);
                    fs_string_copy_range(output, output_cursor, callback_replacement, 0, callback_length);
                    output_cursor += callback_length;
                } else {
                    output_cursor += fs_string_write_replacement(output, output_cursor, input, replacement_string, match_position, search_length);
                }
                source_cursor = match_position + search_length;
                write_index += 1;
            }
            let suffix_length: i32 = input_length - source_cursor;
            fs_string_copy_range(output, output_cursor, input, source_cursor, suffix_length);
            return String { data: output, length: output_length as i32 };
        }

        // Seed once, then double from the already-written prefix using Wasm GC
        // array.copy. A short filler is truncated by UTF-16 code unit.
        fn fs_string_write_repeated(out: I32Array, offset: i32, value: anyref, value_length: i32, count: i32) {
            if value_length == 1 {
                array_fill(I32Array, out, offset, fs_regex_string_code(value, 0), count);
                return;
            }
            let written: i32 = value_length;
            if written > count { written = count; }
            fs_string_copy_prefix(out, offset, value, written);
            while written < count {
                let amount: i32 = count - written;
                if amount > written { amount = written; }
                array_copy(I32Array, I32Array, out, offset + written, out, offset, amount);
                written += amount;
            }
        }

        fn String_repeat(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            if is_null_or_undefined(this) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid string receiver")));
            }
            let text: anyref = this;
            if !ref_test!(text, String) && !ref_test!(text, StaticString) { text = ToString(text); }
            let count_arg: anyref = first_argument_or_null(arguments);
            let count: f64 = 0.0;
            // ToIntegerOrInfinity(undefined) is zero; avoid allocating the
            // temporary NaN Number that ToNumber would otherwise create.
            if !ref_test!(count_arg, null) { count = ToNumber(count_arg).value; }
            if count != count { count = 0.0; }
            count = trunc!(count);
            if count < 0.0 || count == f64::INFINITY {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid repeat count")));
            }
            if count == 0.0 { return new_static_string(data!(""), 0); }
            let length: i32 = fs_regex_string_length(text);
            if length == 0 || count == 1.0 { return text; }
            if count >= 2147483648.0 { fs_generated_string_limit(); }
            let total: i64 = (length as i64) * ((count as i32) as i64);
            if total > (2147483647 as i64) { fs_generated_string_limit(); }
            let output_length: i32 = total as i32;
            let output: I32Array = [0; output_length];
            fs_string_write_repeated(output, 0, text, length, output_length);
            return String { data: output, length: output_length };
        }

        fn fs_string_pad(this: anyref, arguments: JSArgs, prepend: i32) -> anyref {
            if is_null_or_undefined(this) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid string receiver")));
            }
            let text: anyref = this;
            if !ref_test!(text, String) && !ref_test!(text, StaticString) { text = ToString(text); }
            let max_arg: anyref = first_argument_or_null(arguments);
            let max_length: f64 = 0.0;
            if !ref_test!(max_arg, null) { max_length = ToNumber(max_arg).value; }
            if max_length != max_length || max_length <= 0.0 { max_length = 0.0; }
            else { max_length = trunc!(max_length); }
            let length: i32 = fs_regex_string_length(text);
            if max_length <= (length as f64) { return text; }
            let filler: anyref = null;
            if len!(arguments) > 1 { filler = arguments[1]; }
            let default_filler: i32 = ref_test!(filler, null);
            let filler_length: i32 = 1;
            if !default_filler {
                if !ref_test!(filler, String) && !ref_test!(filler, StaticString) { filler = ToString(filler); }
                filler_length = fs_regex_string_length(filler);
                if filler_length == 0 { return text; }
            }
            if max_length >= 2147483648.0 { fs_generated_string_limit(); }
            let output_length: i32 = max_length as i32;
            let fill_length: i32 = output_length - length;
            let output: I32Array = [0; output_length];
            let text_start: i32 = 0;
            let filler_start: i32 = length;
            if prepend { text_start = fill_length; filler_start = 0; }
            fs_string_copy_prefix(output, text_start, text, length);
            if default_filler { array_fill(I32Array, output, filler_start, ' ', fill_length); }
            else { fs_string_write_repeated(output, filler_start, filler, filler_length, fill_length); }
            return String { data: output, length: output_length };
        }

        fn String_padStart(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_string_pad(this, arguments, 1);
        }

        fn String_padEnd(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_string_pad(this, arguments, 0);
        }

        fn fs_literal_regex_index(text: anyref, pattern: anyref) -> i32 {
            // An undefined argument creates an empty pattern; avoid even an
            // empty String allocation when only a search index is requested.
            if ref_test!(pattern, null) { return 0; }
            let pattern_length: i32 = fs_regex_string_length(pattern);
            let text_length: i32 = fs_regex_string_length(text);
            let i: i32 = 0;
            while i < pattern_length {
                let c: i32 = fs_regex_string_code(pattern, i);
                if c == 46 || c == 94 || c == 36 || c == 42 || c == 43 || c == 63 ||
                   c == 40 || c == 41 || c == 91 || c == 93 || c == 123 || c == 125 ||
                   c == 124 || c == 92 {
                    throw!(JSException, create_error(data!("TypeError"), create_string_from_array("RegExp pattern requires unsupported regex engine")));
                }
                i += 1;
            }
            if pattern_length > text_length { return -1; }
            i = 0;
            while i <= text_length - pattern_length {
                let j: i32 = 0;
                while j < pattern_length {
                    if fs_regex_string_code(text, i + j) != fs_regex_string_code(pattern, j) { break; }
                    j += 1;
                }
                if j == pattern_length { return i; }
                i += 1;
            }
            return -1;
        }

        fn fs_string_regex_protocol(this: anyref, pattern_arg: anyref, symbol: Symbol, match_result: i32) -> anyref {
            if is_null_or_undefined(this) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid string receiver")));
            }
            // ES dispatches the well-known method only for an object argument;
            // primitives proceed to RegExp creation without prototype lookup.
            if is_object(pattern_arg) {
                let method: anyref = get_property_value_sym(pattern_arg, symbol);
                if !is_null_or_undefined(method) {
                    if !ref_test!(method, Function) {
                        throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Regex protocol method is not callable")));
                    }
                    return call_function(method, pattern_arg, create_arguments_1(this), null);
                }
            }
            // Existing literal strings can be read directly from their static
            // representation. Other values still undergo observable ToString
            // in specification order, with no host boundary or per-unit copy.
            let text: anyref = this;
            if !ref_test!(text, String) && !ref_test!(text, StaticString) { text = ToString(text); }
            let pattern: anyref = pattern_arg;
            if !ref_test!(pattern, null) && !ref_test!(pattern, String) && !ref_test!(pattern, StaticString) {
                pattern = ToString(pattern);
            }
            let index: i32 = fs_literal_regex_index(text, pattern);
            if match_result == 0 { return new_number(index as f64); }
            if index < 0 { let no_match: i31ref = 2 as i31ref; return no_match; }
            // Match arrays expose ordinary strings. Materialize only after a
            // successful match so searches and misses need no literal copies.
            if ref_test!(pattern, null) { pattern = create_string_from_array(""); }
            else { pattern = ToString(pattern); }
            text = ToString(text);
            let result: Array = create_array(1);
            let elements: AnyrefArray = result.array;
            elements[0] = pattern;
            // RegExp match metadata is created as own data properties; it
            // must not invoke a setter installed on Array.prototype.
            let properties: PropertyMap = fs_array_properties(result);
            propertymap_set(properties, data!("index"), create_property(new_number(index as f64)));
            propertymap_set(properties, data!("input"), create_property(text));
            propertymap_set(properties, data!("groups"), create_property(null));
            return result;
        }

        fn String_match(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_string_regex_protocol(this, first_argument_or_null(arguments), symbol_match as Symbol, 1);
        }

        fn String_search(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_string_regex_protocol(this, first_argument_or_null(arguments), symbol_search as Symbol, 0);
        }

        fn String_split(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            if is_null_or_undefined(this) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid string receiver")));
            }
            let separator_arg: anyref = first_argument_or_null(arguments);
            let limit_arg: anyref = second_argument_or_null(arguments);
            if is_object(separator_arg) {
                let splitter: anyref = get_property_value_sym(separator_arg, symbol_split as Symbol);
                if !is_null_or_undefined(splitter) {
                    if !ref_test!(splitter, Function) {
                        throw!(JSException, create_error(data!("TypeError"), create_string_from_array("String split protocol method is not callable")));
                    }
                    return call_function(splitter as Function, separator_arg, create_arguments_2(this, limit_arg), null);
                }
            }
            // All observable coercions precede the output allocation, even
            // when the limit is zero. ToInt32 has ToUint32's same low bits.
            let input: anyref = this;
            if !ref_test!(input, String) && !ref_test!(input, StaticString) { input = ToString(input); }
            let uint32_modulus: i64 = (1 as i64) << (32 as i64);
            let limit: i64 = uint32_modulus - (1 as i64);
            if !ref_test!(limit_arg, null) { limit = (ToInt32(limit_arg) as i64) & (uint32_modulus - (1 as i64)); }
            let separator: anyref = separator_arg;
            if !ref_test!(separator, String) && !ref_test!(separator, StaticString) { separator = ToString(separator); }
            if limit == (0 as i64) { return create_array(0); }
            if ref_test!(separator_arg, null) {
                let result: Array = create_array(1);
                let elements: AnyrefArray = result.array;
                elements[0] = input;
                return result;
            }
            let input_length: i32 = fs_regex_string_length(input);
            let separator_length: i32 = fs_regex_string_length(separator);
            if separator_length == 0 {
                let count: i32 = input_length;
                if limit < count as i64 { count = limit as i32; }
                let result: Array = create_array(count);
                let elements: AnyrefArray = result.array;
                let index: i32 = 0;
                while index < count {
                    elements[index] = fs_indexed_slice(input, index, index + 1, input_length);
                    index += 1;
                }
                return result;
            }
            // A fresh dense array has no observable setters. Count first to
            // allocate once; each emitted substring owns only its own units.
            let count: i32 = 1;
            let position: i32 = 0;
            while (count as i64) < limit {
                let matched: i32 = fs_string_index_of(input, separator, position);
                if matched < 0 { break; }
                if count == 2147483647 { fs_generated_string_limit(); }
                count += 1;
                position = matched + separator_length;
            }
            let result: Array = create_array(count);
            let elements: AnyrefArray = result.array;
            position = 0;
            let index: i32 = 0;
            while index < count {
                let matched: i32 = fs_string_index_of(input, separator, position);
                if matched < 0 { matched = input_length; }
                elements[index] = fs_indexed_slice(input, position, matched, input_length);
                position = matched + separator_length;
                index += 1;
            }
            return result;
        }

        fn create_boolean_prototype(constructor: Function) -> Object {
            let object: Object = create_object();
            // %Boolean.prototype% is itself a Boolean wrapper containing false.
            object.value = new_boolean(0);
            set_property(object, data!("constructor"), Property {
                value: constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("toString"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Boolean_toString, null), data!("toString"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("valueOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Boolean_valueOf, null), data!("valueOf"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            return object;
        }

        fn create_number_prototype() -> Object {
            let object: Object = create_object();
            // %Number.prototype% itself has [[NumberData]] equal to +0.
            object.value = new_number(0.0);

            set_property(object, data!("toString"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Number_toString, null), data!("toString"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(object, data!("valueOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Number_valueOf, null), data!("valueOf"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            return object;
        }

        fn create_bigint_prototype() -> Object {
            let object: Object = create_object();

            set_property(object, data!("toString"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, BigInt_toString, null), data!("toString"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(object, data!("valueOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, BigInt_valueOf, null), data!("valueOf"), 0),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property_sym(object, symbol_to_string_tag as Symbol, Property {
                value: new_static_string(data!("BigInt"), 6), flags: PROPERTY_CONFIGURABLE, key: 0
            });

            return object;
        }

        fn fs_symbol_value(this: anyref) -> Symbol {
            let value: anyref = this;
            if ref_test!(value, Object) {
                value = (value as Object).value;
            }
            if !ref_test!(value, Symbol) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Symbol method requires a symbol receiver")));
            }
            return value as Symbol;
        }

        fn Symbol_description(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: Symbol = fs_symbol_value(this);
            return value.description;
        }

        fn fs_symbol_descriptive_string(symbol: Symbol) -> String {
            let description: String = create_empty_string();
            if !ref_test!(symbol.description, null) {
                description = symbol.description as String;
            }
            return add_strings(add_strings(create_string_from_array("Symbol("), description), create_string_from_array(")"));
        }

        fn Symbol_toString(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_symbol_descriptive_string(fs_symbol_value(this));
        }

        fn Symbol_valueOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_symbol_value(this);
        }

        fn Symbol_toPrimitive(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_symbol_value(this);
        }

        fn String_charCodeAt(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let text: anyref = fs_indexed_string_receiver(this);
            let length: i32 = fs_regex_string_length(text);
            let index: f64 = fs_indexed_integer(first_argument_or_null(arguments));
            if index < 0.0 || index >= (length as f64) { return new_number(f64::NAN); }
            return new_number(fs_regex_string_code(text, index as i32) as f64);
        }

        fn String_charAt(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let text: anyref = fs_indexed_string_receiver(this);
            let length: i32 = fs_regex_string_length(text);
            let index: f64 = fs_indexed_integer(first_argument_or_null(arguments));
            if index < 0.0 || index >= (length as f64) { return new_static_string(data!(""), 0); }
            let offset: i32 = index as i32;
            return fs_indexed_slice(text, offset, offset + 1, length);
        }

        // Keep literal strings in their static representation where possible;
        // only non-string receivers undergo observable ToString conversion.
        fn fs_indexed_string_receiver(this: anyref) -> anyref {
            if is_null_or_undefined(this) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid string receiver")));
            }
            if ref_test!(this, String) || ref_test!(this, StaticString) { return this; }
            return ToString(this);
        }

        fn fs_indexed_integer(argument: anyref) -> f64 {
            // ToIntegerOrInfinity(undefined) is zero, without a Number box.
            if ref_test!(argument, null) { return 0.0; }
            let value: f64 = ToNumber(argument).value;
            if value != value { return 0.0; }
            return trunc!(value);
        }

        fn fs_indexed_clamp(value: f64, length: i32) -> i32 {
            if value <= 0.0 { return 0; }
            if value >= (length as f64) { return length; }
            return value as i32;
        }

        fn fs_indexed_slice(text: anyref, start: i32, end: i32, length: i32) -> anyref {
            if start == 0 && end == length { return text; }
            let count: i32 = end - start;
            if count == 0 { return new_static_string(data!(""), 0); }
            let output: I32Array = [0; count];
            if ref_test!(text, String) {
                let source: String = text as String;
                array_copy(I32Array, I32Array, output, 0, source.data, start, count);
            } else {
                let i: i32 = 0;
                while i < count {
                    output[i] = fs_regex_string_code(text, start + i);
                    i += 1;
                }
            }
            return String { data: output, length: count };
        }

        fn fs_slice_position(value: f64, length: i32) -> i32 {
            if value < 0.0 { value = (length as f64) + value; }
            return fs_indexed_clamp(value, length);
        }

        fn String_slice(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let text: anyref = fs_indexed_string_receiver(this);
            let length: i32 = fs_regex_string_length(text);
            let start: i32 = fs_slice_position(fs_indexed_integer(first_argument_or_null(arguments)), length);
            let end_argument: anyref = null;
            if len!(arguments) > 1 { end_argument = arguments[1]; }
            let end: i32 = length;
            if !ref_test!(end_argument, null) { end = fs_slice_position(fs_indexed_integer(end_argument), length); }
            if end < start { end = start; }
            return fs_indexed_slice(text, start, end, length);
        }

        // The first malformed UTF-16 code unit, or length when all are paired.
        fn fs_first_unpaired_surrogate(text: anyref, length: i32) -> i32 {
            let i: i32 = 0;
            while i < length {
                let code: i32 = fs_regex_string_code(text, i);
                if code >= 0xd800 && code <= 0xdbff {
                    if i + 1 >= length { return i; }
                    let next: i32 = fs_regex_string_code(text, i + 1);
                    if next < 0xdc00 || next > 0xdfff { return i; }
                    i += 2;
                } else {
                    if code >= 0xdc00 && code <= 0xdfff { return i; }
                    i += 1;
                }
            }
            return length;
        }

        fn String_isWellFormed(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let text: anyref = fs_indexed_string_receiver(this);
            let length: i32 = fs_regex_string_length(text);
            return new_boolean(fs_first_unpaired_surrogate(text, length) == length);
        }

        fn String_toWellFormed(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let text: anyref = fs_indexed_string_receiver(this);
            let length: i32 = fs_regex_string_length(text);
            let first: i32 = fs_first_unpaired_surrogate(text, length);
            if first == length { return text; }
            let output: I32Array = [0; length];
            if ref_test!(text, String) {
                let source: String = text as String;
                array_copy(I32Array, I32Array, output, 0, source.data, 0, length);
            } else {
                let j: i32 = 0;
                while j < length { output[j] = fs_regex_string_code(text, j); j += 1; }
            }
            let i: i32 = first;
            while i < length {
                let code: i32 = output[i];
                if code >= 0xd800 && code <= 0xdbff {
                    let paired: i32 = 0;
                    if i + 1 < length {
                        let next: i32 = output[i + 1];
                        if next >= 0xdc00 && next <= 0xdfff { paired = 1; }
                    }
                    if paired != 0 { i += 2; }
                    else { output[i] = 0xfffd; i += 1; }
                } else {
                    if code >= 0xdc00 && code <= 0xdfff { output[i] = 0xfffd; }
                    i += 1;
                }
            }
            return String { data: output, length: length };
        }

        // Keep already-string arguments in their existing representation.
        fn fs_concat_string(value: anyref) -> anyref {
            if ref_test!(value, String) || ref_test!(value, StaticString) { return value; }
            return ToString(value);
        }

        fn fs_concat_copy(text: anyref, output: I32Array, offset: i32) -> i32 {
            let length: i32 = fs_regex_string_length(text);
            if ref_test!(text, String) {
                let source: String = text as String;
                array_copy(I32Array, I32Array, output, offset, source.data, 0, length);
            } else {
                let i: i32 = 0;
                while i < length { output[offset + i] = fs_regex_string_code(text, i); i += 1; }
            }
            return offset + length;
        }

        fn String_concat(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let first: anyref = fs_indexed_string_receiver(this);
            let total: i32 = fs_regex_string_length(first);
            let count: i32 = len!(arguments);
            if count == 0 { return first; }
            if count == 1 {
                let second: anyref = fs_concat_string(arguments[0]);
                let length: i32 = fs_regex_string_length(second);
                if length == 0 { return first; }
                if total == 0 { return second; }
                if length > 2147483647 - total {
                    throw!(JSException, create_error(data!("RangeError"), create_string_from_array("String is too long")));
                }
                let output: I32Array = [0; total + length];
                let offset: i32 = fs_concat_copy(first, output, 0);
                fs_concat_copy(second, output, offset);
                return create_string_from_array(output);
            }
            // Only materialize a segment list once two non-empty strings exist.
            // It remains rooted solely for this call, preserving conversion order
            // and avoiding repeat ToString calls and repeated concatenation.
            let segments: anyref = null;
            let used: i32 = 0;
            let i: i32 = 0;
            while i < count {
                let piece: anyref = fs_concat_string(arguments[i]);
                let length: i32 = fs_regex_string_length(piece);
                if length != 0 {
                    if length > 2147483647 - total {
                        throw!(JSException, create_error(data!("RangeError"), create_string_from_array("String is too long")));
                    }
                    if total == 0 { first = piece; }
                    else {
                        if ref_test!(segments, null) { let allocated: JSArgs = [null; count]; segments = allocated; }
                        let list: JSArgs = segments as JSArgs;
                        list[used] = piece;
                        used += 1;
                    }
                    total += length;
                }
                i += 1;
            }
            if used == 0 { return first; }
            let output: I32Array = [0; total];
            let offset: i32 = fs_concat_copy(first, output, 0);
            let list: JSArgs = segments as JSArgs;
            i = 0;
            while i < used { offset = fs_concat_copy(list[i], output, offset); i += 1; }
            return create_string_from_array(output);
        }

        fn String_substring(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let text: anyref = fs_indexed_string_receiver(this);
            let length: i32 = fs_regex_string_length(text);
            let start: i32 = fs_indexed_clamp(fs_indexed_integer(first_argument_or_null(arguments)), length);
            let end_argument: anyref = null;
            if len!(arguments) > 1 { end_argument = arguments[1]; }
            let end: i32 = length;
            if !ref_test!(end_argument, null) { end = fs_indexed_clamp(fs_indexed_integer(end_argument), length); }
            if start > end { let swap: i32 = start; start = end; end = swap; }
            return fs_indexed_slice(text, start, end, length);
        }

        // Annex B legacy String.prototype.substr(start, length).
        fn String_substr(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let text: anyref = fs_indexed_string_receiver(this);
            let size: i32 = fs_regex_string_length(text);
            let relative_start: Number = ToIntegerOrInfinity(first_argument_or_null(arguments));
            let start: i32;
            if relative_start.value < 0.0 {
                start = fs_indexed_clamp(relative_start.value + (size as f64), size);
            } else {
                start = fs_indexed_clamp(relative_start.value, size);
            }
            let remaining: f64 = (size - start) as f64;
            let relative_length: f64 = remaining;
            // Undefined means through the end; explicit null converts to zero.
            if len!(arguments) > 1 {
                if !ref_test!(arguments[1], null) {
                    relative_length = ToIntegerOrInfinity(arguments[1]).value;
                }
            }
            if relative_length <= 0.0 { return new_static_string(data!(""), 0); }
            if relative_length > remaining { relative_length = remaining; }
            let end: i32 = start + (relative_length as i32);
            return fs_indexed_slice(text, start, end, size);
        }

        fn String_at(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let text: anyref = fs_indexed_string_receiver(this);
            let length: i32 = fs_regex_string_length(text);
            let position: f64 = fs_indexed_integer(first_argument_or_null(arguments));
            if position < 0.0 { position = (length as f64) + position; }
            if position < 0.0 || position >= (length as f64) { return null; }
            let index: i32 = position as i32;
            return fs_indexed_slice(text, index, index + 1, length);
        }

        fn String_codePointAt(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let text: anyref = fs_indexed_string_receiver(this);
            let length: i32 = fs_regex_string_length(text);
            let position: f64 = fs_indexed_integer(first_argument_or_null(arguments));
            if position < 0.0 || position >= (length as f64) { return null; }
            let index: i32 = position as i32;
            let code: i32 = fs_regex_string_code(text, index);
            if code >= 0xd800 && code <= 0xdbff && index + 1 < length {
                let second: i32 = fs_regex_string_code(text, index + 1);
                if second >= 0xdc00 && second <= 0xdfff {
                    code = 0x10000 + (code - 0xd800) * 1024 + second - 0xdc00;
                }
            }
            return new_number(code as f64);
        }

        // Tagged-template arrays are constructed internally, not through
        // user-overridable Array/Object globals or inherited indexed setters.
        fn fs_template_set(array: Array, index: i32, value: anyref) {
            let values: AnyrefArray = array.array;
            values[index] = value;
        }

        fn fs_template_finish(cooked: Array, raw: Array) -> anyref {
            Object_freeze(global_scope as Scope, null, create_arguments_1(raw), null);
            set_property(cooked, data!("raw"), Property { value: raw, flags: 0, key: 0 });
            Object_freeze(global_scope as Scope, null, create_arguments_1(cooked), null);
            return cooked;
        }

        fn String_raw(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let template: anyref = ToObject(first_argument_or_null(arguments));
            let raw: anyref = ToObject(get_property_value(template, data!("raw")));
            let literal_count: f64 = LengthOfArrayLike(raw).value;
            if literal_count == 0.0 { return new_static_string(data!(""), 0); }

            // A piece is either one raw element or, if present, the subsequent
            // substitution. Materialize a reference list only after the second
            // nonempty piece; never allocate from untrusted raw.length.
            let first: anyref = null;
            let pieces: Nullable<JSArgs> = null;
            let used: i32 = 0;
            let total: i32 = 0;
            let index: f64 = 0 as f64;
            let substitution_count: i32 = len!(arguments) - 1;
            while index < literal_count {
                let piece: anyref = fs_concat_string(fs_get_numeric_index(raw, index));
                let substitution: i32 = 0;
                while 1 == 1 {
                    let length: i32 = fs_regex_string_length(piece);
                    if length != 0 {
                        if length > 2147483647 - total { fs_generated_string_limit(); }
                        if ref_test!(first, null) { first = piece; }
                        else {
                            if ref_test!(pieces, null) {
                                pieces = [null; 4];
                            } else {
                                let old: JSArgs = pieces as JSArgs;
                                if used == len!(old) {
                                    let capacity: i32 = len!(old);
                                    let next_capacity: i32 = 2147483647;
                                    if capacity <= 1073741823 { next_capacity = capacity * 2; }
                                    let grown: JSArgs = [null; next_capacity];
                                    array_copy(JSArgs, JSArgs, grown, 0, old, 0, used);
                                    pieces = grown;
                                }
                            }
                            let list: JSArgs = pieces as JSArgs;
                            list[used] = piece;
                            used += 1;
                        }
                        total += length;
                    }
                    if substitution != 0 { break; }
                    let next: f64 = index + (1 as f64);
                    if next >= literal_count || index >= (substitution_count as f64) { break; }
                    // index is below the signed-i32 argument count here.
                    piece = fs_concat_string(arguments[(index as i32) + 1]);
                    substitution = 1;
                }
                index += (1 as f64);
            }
            if ref_test!(first, null) { return new_static_string(data!(""), 0); }
            if used == 0 { return first; }
            let output: I32Array = [0; total];
            let offset: i32 = fs_concat_copy(first, output, 0);
            let list: JSArgs = pieces as JSArgs;
            let j: i32 = 0;
            while j < used { offset = fs_concat_copy(list[j], output, offset); j += 1; }
            return create_string_from_array(output);
        }

        fn String_fromCharCode(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let length: i32 = len!(arguments);
            if length == 0 { return new_static_string(data!(""), 0); }
            let data: I32Array = [0; length];
            let i: i32 = 0;
            while i < length {
                data[i] = ToInt32(arguments[i]) & 65535;
                i += 1;
            }
            return create_string_from_array(data);
        }

        fn fs_code_point(argument: anyref) -> i32 {
            let value: f64 = ToNumber(argument).value;
            if value != value || value < 0.0 || value > 1114111.0 || trunc!(value) != value {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid code point")));
            }
            return value as i32;
        }

        fn String_fromCodePoint(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let count: i32 = len!(arguments);
            if count == 0 { return new_static_string(data!(""), 0); }
            if count == 1 {
                let code: i32 = fs_code_point(arguments[0]);
                if code <= 0xffff { return create_string_from_array([code]); }
                code -= 0x10000;
                return create_string_from_array([0xd800 + (code >> 10), 0xdc00 + (code & 1023)]);
            }
            // Coerce each argument exactly once, in order. BMP-only strings use
            // this array directly; supplementary code points need an exact-sized
            // final UTF-16 array after all observable conversions succeed.
            let codes: I32Array = [0; count];
            let extra: i32 = 0;
            let i: i32 = 0;
            while i < count {
                let code: i32 = fs_code_point(arguments[i]);
                codes[i] = code;
                if code > 0xffff { extra += 1; }
                i += 1;
            }
            if extra == 0 { return create_string_from_array(codes); }
            if extra > 2147483647 - count {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("String is too long")));
            }
            let output: I32Array = [0; count + extra];
            i = 0;
            let offset: i32 = 0;
            while i < count {
                let code: i32 = codes[i];
                if code <= 0xffff { output[offset] = code; offset += 1; }
                else {
                    code -= 0x10000;
                    output[offset] = 0xd800 + (code >> 10);
                    output[offset + 1] = 0xdc00 + (code & 1023);
                    offset += 2;
                }
                i += 1;
            }
            return create_string_from_array(output);
        }

        fn fs_string_wrapper_value(value: anyref) -> anyref {
            if ref_test!(value, String) || ref_test!(value, StaticString) { return value; }
            if ref_test!(value, Object) {
                let inner: anyref = (value as Object).value;
                if ref_test!(inner, String) || ref_test!(inner, StaticString) { return inner; }
            }
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("String receiver required")));
        }

        fn String_toString(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_string_wrapper_value(this);
        }

        fn String_valueOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_string_wrapper_value(this);
        }

        fn Object_valueOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return ToObject(this);
        }

        fn fs_object_define_legacy_accessor(this: anyref, arguments: JSArgs, is_getter: i32) {
            let object: anyref = ToObject(this);
            let accessor: anyref = second_argument_or_null(arguments);
            if !ref_test!(accessor, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Accessor must be callable")));
            }
            let key: anyref = ToPropertyKey(first_argument_or_null(arguments));
            let getter: anyref = null;
            let setter: anyref = null;
            if is_getter { getter = accessor; }
            else { setter = accessor; }
            if !fs_apply_property_descriptor(
                object, key,
                1, 1,
                1, 1,
                0, null,
                0, 0,
                is_getter, getter,
                !is_getter, setter) {
                fs_invalid_descriptor();
            }
        }

        fn Object_defineGetter(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            fs_object_define_legacy_accessor(this, arguments, 1);
            return null;
        }

        fn Object_defineSetter(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            fs_object_define_legacy_accessor(this, arguments, 0);
            return null;
        }

        fn fs_object_lookup_legacy_accessor(this: anyref, key_argument: anyref, is_getter: i32) -> anyref {
            let object: anyref = ToObject(this);
            let key: anyref = ToPropertyKey(key_argument);
            let current: anyref = object;
            while !ref_test!(current, null) {
                let property: Nullable<Property> = null;
                if ref_test!(key, Symbol) { property = get_own_property_sym(current, key as Symbol); }
                else { property = get_own_property_str(current, key); }
                if !ref_test!(property, null) {
                    let entry: Property = property as Property;
                    if entry.flags & (PROPERTY_IS_GETTER | PROPERTY_IS_SETTER) != 0 &&
                        ref_test!(entry.value, AccessorMethod) {
                        let accessor: AccessorMethod = entry.value as AccessorMethod;
                        if is_getter { return accessor.get; }
                        return accessor.set;
                    }
                    return null;
                }
                // Dense array elements and binary/string exotic indices are
                // not stored in the property map, but still shadow ancestors.
                if fs_has_own_key(current, key) { return null; }
                if ref_test!(current, Array) { current = (current as Array).own_prototype; }
                else { current = get_own_prototype(current); }
            }
            return null;
        }

        fn Object_lookupGetter(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_object_lookup_legacy_accessor(this, first_argument_or_null(arguments), 1);
        }

        fn Object_lookupSetter(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_object_lookup_legacy_accessor(this, first_argument_or_null(arguments), 0);
        }

        fn fs_this_boolean_value(this: anyref) -> i31ref {
            let value: anyref = this;
            if ref_test!(value, Object) { value = (value as Object).value; }
            if !is_boolean(value) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Boolean method requires a Boolean receiver")));
            }
            return value as i31ref;
        }

        fn Boolean_toString(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            let value: i31ref = fs_this_boolean_value(this);
            if value == 0 { return new_static_string(data!("false"), 5); }
            return new_static_string(data!("true"), 4);
        }

        fn Boolean_valueOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_this_boolean_value(this);
        }

        fn fs_this_number_value(this: anyref) -> Number {
            let value: anyref = this;
            if ref_test!(value, Object) { value = (value as Object).value; }
            if !ref_test!(value, Number) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Number method requires a Number receiver")));
            }
            return value as Number;
        }

        // Exact safe-integer conversion in radices 2..36. Work entirely in
        // i64 and write into the existing scratch memory, then create the
        // resulting String once. Nondecimal fractions and larger integers
        // need a shortest-round-trip algorithm and are not approximated here.
        fn fs_number_safe_integer_to_string(value: f64, radix: i32) -> String {
            let negative: i32 = value < 0.0;
            let magnitude: f64 = value;
            if negative { magnitude = -value; }
            let base: i64 = radix as i64;
            let number: i64 = magnitude as i64;
            let remaining: i64 = number;
            let count: i32 = 0;
            while remaining > 0 {
                remaining = remaining / base;
                count += 1;
            }
            let length: i32 = count + negative;
            let offset: i32 = free_memory_offset;
            if negative { memory::<i8>[offset] = '-'; }
            remaining = number;
            let i: i32 = 0;
            while remaining > 0 {
                let quotient: i64 = remaining / base;
                let digit: i32 = (remaining - quotient * base) as i32;
                let code: i32 = '0' + digit;
                if digit >= 10 { code = 'a' + digit - 10; }
                memory::<i8>[offset + length - 1 - i] = code;
                remaining = quotient;
                i += 1;
            }
            return memory_to_string(offset, length);
        }

        // Fixed-size, little-endian 24-bit limbs. A binary64 and its rounding
        // interval require at most 1,082 bits during base normalization;
        // 64 limbs provide 1,536 bits and bound every temporary allocation.
        fn fs_radix_capacity_error() {
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Radix conversion capacity exceeded")));
        }

        fn fs_radix_big_set_shift(out: I32Array, value: i64, shift: i32) {
            let remaining: i64 = value;
            let index: i32 = shift / 24;
            let bits: i32 = shift - index * 24;
            let multiplier: i64 = 1;
            let i: i32 = 0;
            while i < bits { multiplier = multiplier * (2 as i64); i += 1; }
            let carry: i64 = 0;
            let limb: i64 = 16777216 as i64;
            while remaining != (0 as i64) || carry != (0 as i64) {
                if index >= 64 { fs_radix_capacity_error(); }
                let next: i64 = remaining / limb;
                let part: i64 = remaining - next * limb;
                let combined: i64 = part * multiplier + carry;
                carry = combined / limb;
                out[index] = (combined - carry * limb) as i32;
                remaining = next;
                index += 1;
            }
        }

        fn fs_radix_big_copy(out: I32Array, value: I32Array) {
            array_copy(I32Array, I32Array, out, 0, value, 0, 64);
        }

        fn fs_radix_big_mul(value: I32Array, factor: i32) {
            let carry: i32 = 0;
            let i: i32 = 0;
            while i < 64 {
                // factor <= 36, so the intermediate fits in signed i32.
                let product: i32 = value[i] * factor + carry;
                carry = product / 16777216;
                value[i] = product - carry * 16777216;
                i += 1;
            }
            if carry != 0 { fs_radix_capacity_error(); }
        }

        fn fs_radix_big_compare(left: I32Array, right: I32Array) -> i32 {
            let i: i32 = 63;
            while i >= 0 {
                if left[i] < right[i] { return -1; }
                if left[i] > right[i] { return 1; }
                i -= 1;
            }
            return 0;
        }

        // Caller ensures left >= right.
        fn fs_radix_big_sub(left: I32Array, right: I32Array) {
            let borrow: i32 = 0;
            let i: i32 = 0;
            while i < 64 {
                let difference: i32 = left[i] - right[i] - borrow;
                borrow = 0;
                if difference < 0 { difference += 16777216; borrow = 1; }
                left[i] = difference;
                i += 1;
            }
        }

        fn fs_radix_big_add(out: I32Array, left: I32Array, right: I32Array) {
            let carry: i32 = 0;
            let i: i32 = 0;
            while i < 64 {
                let sum: i32 = left[i] + right[i] + carry;
                carry = 0;
                if sum >= 16777216 { sum -= 16777216; carry = 1; }
                out[i] = sum;
                i += 1;
            }
            if carry != 0 { fs_radix_capacity_error(); }
        }

        // Exact interval digit generation for nondecimal finite binary64s.
        // The lower and upper margins represent half the adjacent binary64
        // spacing; powers of two have an asymmetric lower margin except at
        // the normal/subnormal boundary. Even significands include endpoints.
        fn fs_number_radix_to_string(value: f64, radix: i32) -> String {
            let negative: i32 = value < 0.0;
            let scaled: f64 = value;
            if negative { scaled = -value; }
            let exponent: i32 = 0;
            while scaled < 4503599627370496.0 { scaled = scaled * 2.0; exponent -= 1; }
            while scaled >= 9007199254740992.0 { scaled = scaled / 2.0; exponent += 1; }
            while exponent < -1074 { scaled = scaled / 2.0; exponent += 1; }
            let mantissa: i64 = scaled as i64;
            let inclusive: i32 = mantissa - (mantissa / (2 as i64)) * (2 as i64) == (0 as i64);

            let r: I32Array = [0; 64];
            let s: I32Array = [0; 64];
            let lower: I32Array = [0; 64];
            let upper: I32Array = [0; 64];
            let scratch: I32Array = [0; 64];
            let numerator_shift: i32 = 0;
            let denominator_shift: i32 = 0;
            if exponent >= 2 { numerator_shift = exponent - 2; }
            else { denominator_shift = 2 - exponent; }
            fs_radix_big_set_shift(r, mantissa * (4 as i64), numerator_shift);
            fs_radix_big_set_shift(s, 1 as i64, denominator_shift);
            let lower_margin: i64 = 2 as i64;
            if scaled == 4503599627370496.0 && exponent > -1074 { lower_margin = 1 as i64; }
            fs_radix_big_set_shift(lower, lower_margin, numerator_shift);
            fs_radix_big_set_shift(upper, 2 as i64, numerator_shift);

            // Normalize the value into [1, radix), scaling margins together
            // with the numerator when the original magnitude is below one.
            let n: i32 = 1;
            if fs_radix_big_compare(r, s) >= 0 {
                while 1 == 1 {
                    fs_radix_big_copy(scratch, s);
                    fs_radix_big_mul(scratch, radix);
                    if fs_radix_big_compare(r, scratch) < 0 { break; }
                    fs_radix_big_copy(s, scratch);
                    n += 1;
                }
            } else {
                while fs_radix_big_compare(r, s) < 0 {
                    fs_radix_big_mul(r, radix);
                    fs_radix_big_mul(lower, radix);
                    fs_radix_big_mul(upper, radix);
                    n -= 1;
                }
            }

            let digits: I32Array = [0; 64];
            let count: i32 = 0;
            let parity: i32 = 0;
            while 1 == 1 {
                let digit: i32 = 0;
                while fs_radix_big_compare(r, s) >= 0 {
                    fs_radix_big_sub(r, s);
                    digit += 1;
                }
                if digit >= radix { fs_radix_capacity_error(); }
                if count >= 64 { fs_radix_capacity_error(); }
                digits[count] = digit;
                count += 1;
                parity = parity * radix + digit;
                parity = parity - (parity / 2) * 2;

                let lower_cmp: i32 = fs_radix_big_compare(r, lower);
                let down: i32 = lower_cmp < 0 || (inclusive && lower_cmp == 0);
                fs_radix_big_add(scratch, r, upper);
                let upper_cmp: i32 = fs_radix_big_compare(scratch, s);
                let up: i32 = upper_cmp > 0 || (inclusive && upper_cmp == 0);
                if down || up {
                    let round_up: i32 = 0;
                    if up {
                        if !down { round_up = 1; }
                        else {
                            fs_radix_big_copy(scratch, r);
                            fs_radix_big_mul(scratch, 2);
                            let midpoint: i32 = fs_radix_big_compare(scratch, s);
                            if midpoint > 0 || (midpoint == 0 && parity != 0) { round_up = 1; }
                        }
                    }
                    if round_up {
                        let i: i32 = count - 1;
                        while i >= 0 {
                            digits[i] = digits[i] + 1;
                            if digits[i] < radix { break; }
                            digits[i] = 0;
                            i -= 1;
                        }
                        if i < 0 { digits[0] = 1; count = 1; n += 1; }
                    }
                    while count > 1 {
                        if digits[count - 1] != 0 { break; }
                        count -= 1;
                    }
                    break;
                }
                fs_radix_big_mul(r, radix);
                fs_radix_big_mul(lower, radix);
                fs_radix_big_mul(upper, radix);
            }

            let length: i32 = count;
            if n <= 0 { length = 2 - n + count; }
            else if n >= count { length = n; }
            else { length = count + 1; }
            length += negative;
            if length > 1080 { fs_radix_capacity_error(); }
            let out: I32Array = [0; length];
            let pos: i32 = 0;
            if negative { out[pos] = '-'; pos += 1; }
            if n <= 0 {
                out[pos] = '0'; out[pos + 1] = '.'; pos += 2;
                let zeros: i32 = -n;
                while zeros > 0 { out[pos] = '0'; pos += 1; zeros -= 1; }
            }
            let i: i32 = 0;
            while i < count {
                if n > 0 && i == n { out[pos] = '.'; pos += 1; }
                let digit: i32 = digits[i];
                let code: i32 = '0' + digit;
                if digit >= 10 { code = 'a' + digit - 10; }
                out[pos] = code; pos += 1; i += 1;
            }
            while i < n { out[pos] = '0'; pos += 1; i += 1; }
            return String { data: out, length: length };
        }

        fn Number_valueOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_this_number_value(this);
        }

        fn Number_toString(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            // The receiver is checked before radix coercion can invoke user code.
            let number: Number = fs_this_number_value(this);
            let radix: i32 = 10;
            let radix_maybe: anyref = first_argument_or_null(arguments);
            if !ref_test!(radix_maybe, null) {
                let radix_num: Number = ToNumber(radix_maybe) as Number;
                let radix_value: f64 = radix_num.value;
                if radix_value != radix_value { radix_value = 0.0; }
                radix_value = trunc!(radix_value);
                if radix_value < 2.0 || radix_value > 36.0 {
                    throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid radix")));
                }
                radix = radix_value as i32;
            }
            let value: f64 = number.value;
            if value != value { return new_static_string(data!("NaN"), 3); }
            if value == 0.0 { return new_static_string(data!("0"), 1); }
            if value == f64::INFINITY { return new_static_string(data!("Infinity"), 8); }
            if value == f64::NEG_INFINITY { return new_static_string(data!("-Infinity"), 9); }
            if radix == 10 { return NumberToString(number, radix); }
            // Preserve the existing compact integer fast path; all other
            // finite nondecimal values use exact interval digit generation.
            if value < 9007199254740992.0 && value > -9007199254740992.0 && value == trunc!(value) {
                return fs_number_safe_integer_to_string(value, radix);
            }
            return fs_number_radix_to_string(value, radix);
        }

        fn fs_this_bigint_value(this: anyref) -> BigInt {
            let value: anyref = this;
            if ref_test!(value, Object) { value = (value as Object).value; }
            if !ref_test!(value, BigInt) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("BigInt method requires a BigInt receiver")));
            }
            return value as BigInt;
        }

        fn BigInt_valueOf(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            return fs_this_bigint_value(this);
        }

        fn BigInt_toString(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            fs_require_call(meta);
            // Validate the receiver before coercing a potentially observable radix.
            let bigint: BigInt = fs_this_bigint_value(this);
            let radix: i32 = 10;
            let radix_maybe: anyref = first_argument_or_null(arguments);
            if !ref_test!(radix_maybe, null) {
                let number: f64 = ToNumber(radix_maybe).value;
                if number != number { number = 0.0; }
                number = trunc!(number);
                if number < 2.0 || number > 36.0 {
                    throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt radix must be between 2 and 36")));
                }
                radix = number as i32;
            }
            return BigIntToString(bigint, radix);
        }

        fn number_to_string_raw(number: Number) -> String {
            let written_length: i32 = writeF64AsAscii(number.value, free_memory_offset);
            return memory_to_string(free_memory_offset, written_length);
        }

        fn memory_to_string(offset: i32, length: i32) -> String {
            let string_data: I32Array = [0; length];

            // TODO: technically we could read bigger values and split them into i8s
            let mut i: i32 = 0;
            while i < length {
                string_data[i] = memory::<i8>[offset + i];
                i += 1;
            }

            return String {
                data: string_data,
                length: length,
            };
        }

        fn add_to_promise_chain(target_promise: Promise, promise: Promise) {
            let promises: PromisesArray = target_promise.chained_promises;
            let len: i32 = len!(promises);
            let mut i: i32 = 0;

            // Try to find an empty slot in the existing array
            while i < len {
                if ref_test!(promises[i], null) {
                    // Found empty slot, insert here
                    promises[i] = promise;
                    return;
                }
                i += 1;
            }

            // No empty slots found, double array size and try again
            let new_promises: PromisesArray = [null; len * 2];

            // Copy existing promises to new array
            // TODO: this should be done with array.copy, but array.copy is not
            // implemented in Tarnik yet
            i = 0;
            while i < len {
                new_promises[i] = promises[i];
                i += 1;
            }

            // Update target promise with new array
            target_promise.chained_promises = new_promises;

            // Try adding again with expanded array
            add_to_promise_chain(target_promise, promise);
        }

        fn evaluate_rejected(scope: Scope, previous_result: anyref, promise: Promise) {
            let mut arguments: JSArgs = create_arguments_1(previous_result);
            let mut result: anyref;

            try {
                // Handle finally callback if present
                if ref_test!(promise.finally_callback, Function) {
                    result = call_function(promise.finally_callback as Function, null, arguments, null);
                }

                // TODO: is the ordering here important?
                // Handle catch callback if present
                if ref_test!(promise.catch_callback, Function) {
                    result = call_function(promise.catch_callback as Function, null, arguments, null);
                } else {
                    result = previous_result;
                }

                // Reuse arguments array for resolve call
                arguments[0] = result;
                Promise_resolve(scope, promise, arguments, null);
            }
            catch(JSException, argument: anyref) {
                arguments = create_arguments_1(argument);
                Promise_reject(scope, promise, arguments, null);
            }
        }

        fn evaluate_resolved(scope: Scope, previous_result: anyref, promise: Promise) {
            let mut arguments: JSArgs = create_arguments_1(previous_result);
            let mut result: anyref;

            try {
                // Handle finally callback if present
                if ref_test!(promise.finally_callback, Function) {
                    result = call_function(promise.finally_callback as Function, null, arguments, null);
                }

                // Handle then callback if present
                if ref_test!(promise.then_callback, Function) {
                    result = call_function(promise.then_callback as Function, null, arguments, null);
                } else {
                    result = previous_result;
                }

                // Reuse arguments array for resolve call
                arguments[0] = result;
                Promise_resolve(scope, promise, arguments, null);
            }
            catch(JSException, argument: anyref) {
                arguments = create_arguments_1(argument);
                Promise_reject(scope, promise, arguments, null);
            }
        }

        fn Promise_finally(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let new_promise: Promise = create_new_promise();
            new_promise.own_prototype = promise_prototype;
            let promise: Promise = this as Promise;
            let callback_anyref: anyref;

            // If no arguments, return empty promise
            if len!(arguments) == 0 {
                return new_promise;
            }

            // Handle callback if present
            if len!(arguments) > 0 {
                callback_anyref = arguments[0];
                if ref_test!(callback_anyref, Function) {
                    new_promise.finally_callback = callback_anyref as Function;
                }
            }

            // Handle promise state based on current status
            if promise.resolved == 0 {
                // Not resolved - check if errored
                if promise.errored == 0 {
                    // Not resolved or errored - add to chain
                    add_to_promise_chain(promise, new_promise);
                } else {
                    // Errored - evaluate rejection handler
                    evaluate_rejected(scope, promise.error_result, new_promise);
                }
            } else {
                // Already resolved - evaluate fulfillment handler
                evaluate_resolved(scope, promise.success_result, new_promise);
            }

            return new_promise;
        }

        fn set_then_callback(thenable: anyref, callback: Function) {
            let then_function_any: anyref = get_property_value(thenable, data!("then"));

            if ref_test!(then_function_any, Function) {
                if ref_test!(thenable, Promise) {
                    // log(create_arguments_1(create_string_from_array("thenable is a promise")));
                    Promise_then(global_scope as Scope, thenable, create_arguments_1(callback), null);
                } else {
                    // log(create_arguments_1(create_string_from_array("thenable is not a promise")));
                    call_function(then_function_any, thenable, create_arguments_1(callback), null);
                }
            } else {
                let error: anyref = create_error(data!("TypeError"), create_string_from_array("then has to be a function"));
                throw!(JSException, error);
            }
        }

        fn Promise_then(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let new_promise: Promise = create_new_promise();
            new_promise.own_prototype = promise_prototype;
            let promise: Promise = this as Promise;
            let callback_anyref: anyref;

            // If no arguments, return empty promise
            if len!(arguments) == 0 {
                return new_promise;
            }

            // Handle onFulfilled callback if present
            if len!(arguments) > 0 {
                callback_anyref = arguments[0];
                if ref_test!(callback_anyref, Function) {
                    new_promise.then_callback = callback_anyref as Function;
                }
            }

            // Handle onRejected callback if present
            if len!(arguments) > 1 {
                callback_anyref = arguments[1];
                if ref_test!(callback_anyref, Function) {
                    new_promise.catch_callback = callback_anyref as Function;
                }
            }

            // Handle promise state based on current status
            if promise.resolved {
                // Already resolved - evaluate fulfillment handler
                evaluate_resolved(scope, promise.success_result, new_promise);
            } else {
                // Not resolved - check if errored
                if promise.errored {
                    // Errored - evaluate rejection handler
                    evaluate_rejected(scope, promise.error_result, new_promise);
                } else {
                    // Not resolved or errored - add to chain
                    add_to_promise_chain(promise, new_promise);
                }
            }

            return new_promise;
        }

        fn instantiate_promise(resolve: Function) -> Promise {
            let constructor: Function = get_variable(global_scope as Scope, data!("Promise")) as Function;
            let arguments: JSArgs = create_arguments_1(resolve);
            let promise: Promise = call_function(constructor, null, arguments, null) as Promise;

            return return_new_instance_result(promise, null, promise_prototype, constructor) as Promise;
        }

        fn AsyncGenerator_next(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            // this here is generator
            let generator: AsyncGenerator = this as AsyncGenerator;

            let callback: Function = generator.next_callback;

            let callback_scope: Scope = callback.scope;

            // set "special" variables (not accessible from JS), but accessible through our custom
            // generated code
            declare_variable(callback_scope, -1, generator, VARIABLE_VAR);
            // yield result
            declare_variable(callback_scope, -2, first_argument_or_null(arguments), VARIABLE_VAR);

            callback.scope = callback_scope;

            let promise: Promise = instantiate_promise(callback);

            return promise;
            // let generator_result: GeneratorResult = call_function(callback, null, arguments) as GeneratorResult;
            //
            // let result: Object = create_object();
            //
            // let done: i31ref;
            // if generator_result.done {
            //     done = 1 as i31ref;
            // } else {
            //     done = 0 as i31ref;
            // }
            // set_property_value(result, data!("done"), done);
            //
            // set_property_value(result, data!("value"), generator_result.result);
            //
            // generator.next_callback = generator_result.next_callback;
            //
            // return result;
        }

        fn Generator_next(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return Generator_resume(scope, this, arguments, meta, 0);
        }

        fn Generator_return(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return Generator_resume(scope, this, arguments, meta, 1);
        }

        fn Generator_throw(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            return Generator_resume(scope, this, arguments, meta, 2);
        }

        fn Generator_resume(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref, kind: i32) -> anyref {
            fs_require_call(meta);
            if !ref_test!(this, Generator) {
                throw!(JSException, create_error(
                    data!("TypeError"),
                    create_string_from_array("Generator.prototype.next called on incompatible receiver"),
                ));
            }
            // this here is generator
            let generator: Generator = this as Generator;

            // A generator cannot be resumed while its current callback is
            // running. Check before changing state so a caught reentrant call
            // leaves the outer resume intact.
            if generator.executing != 0 {
                throw!(JSException, create_error(
                    data!("TypeError"),
                    create_string_from_array("Generator is already executing"),
                ));
            }
            let value: anyref = first_argument_or_null(arguments);
            let mut resume_arguments: JSArgs = arguments;
            if generator.completed != 0 {
                if kind == 2 { throw!(JSException, value); }
                if kind == 1 { return fs_generator_result(value, 1); }
                return fs_generator_result(null, 1);
            }
            if generator.started == 0 && kind == 1 {
                generator.completed = 1;
                generator.next_callback = new_function(global_scope as Scope, empty_generator_callback, null);
                return fs_generator_result(value, 1);
            }
            if generator.started == 0 && kind == 2 {
                generator.completed = 1;
                generator.next_callback = new_function(global_scope as Scope, empty_generator_callback, null);
                throw!(JSException, value);
            }
            if kind != 0 {
                let packet: GeneratorResume = GeneratorResume { kind: kind, value: value };
                resume_arguments = create_arguments_1(packet);
            }
            generator.executing = 1;

            let callback: Function = generator.next_callback;
            // Wasm requires a non-nullable reference local to be initialized
            // along every control-flow path; the catch arm throws, but the
            // validator does not infer that assignment inside `try` is
            // definite. Keep a nullable temporary and cast after normal exit.
            let mut maybe_generator_result: Nullable<GeneratorResult> = null;
            try {
                generator.started = 1;
                maybe_generator_result = call_function(callback, null, resume_arguments, null) as GeneratorResult;
            } catch(JSException, exception: anyref) {
                generator.executing = 0;
                generator.completed = 1;
                // An abrupt completion from the generator body completes the
                // generator, even though the exception still propagates to
                // the caller. Preserve the error for this call and route later
                // next() calls through the completed-state callback.
                generator.next_callback = new_function(
                    global_scope as Scope,
                    empty_generator_callback,
                    null,
                );
                throw!(JSException, exception);
            } catch(GeneratorReturn, return_value: anyref) {
                generator.executing = 0;
                generator.completed = 1;
                generator.next_callback = new_function(global_scope as Scope, empty_generator_callback, null);
                return fs_generator_result(return_value, 1);
            }
            generator.executing = 0;
            let generator_result: GeneratorResult = maybe_generator_result as GeneratorResult;

            // A delegated yield suspends with the inner iterator result
            // object itself. Returning it directly preserves identity and
            // avoids invoking its `value` getter just to rebuild the outer
            // generator result.
            if generator_result.done == 2 {
                generator.next_callback = generator_result.next_callback;
                generator.executing = 0;
                return generator_result.result;
            }

            let result: Object = create_object();

            let done: i31ref;
            if generator_result.done {
                done = 1 as i31ref;
            } else {
                done = 0 as i31ref;
            }
            set_property_value(result, data!("done"), done);

            set_property_value(result, data!("value"), generator_result.result);

            generator.next_callback = generator_result.next_callback;
            if generator_result.done { generator.completed = 1; }

            return result;
        }

        fn Promise_resolve(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let mut resolve_result: anyref;
            let promise: Promise = this as Promise;
            let promises: PromisesArray = promise.chained_promises;
            let mut i: i32 = 0;
            let chained_promise: Promise;

            // Set resolve result based on arguments
            if len!(arguments) == 0 {
                resolve_result = null;
            } else {
                resolve_result = arguments[0];
            }

            // Update promise state
            promise.success_result = resolve_result;
            promise.resolved = 1;

            // Process chained promises
            let len: i32 = len!(promises);
            while i < len {
                if ref_test!(promises[i], null) == 0 {
                    chained_promise = promises[i] as Promise;
                    evaluate_resolved(scope, resolve_result, chained_promise);
                }
                i += 1;
            }

            return null;
        }

        fn Promise_reject(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let mut reject_result: anyref;
            let promise: Promise = this as Promise;
            let promises: PromisesArray = promise.chained_promises;
            let mut i: i32 = 0;
            let chained_promise: Promise;

            // Set reject result based on arguments
            if len!(arguments) == 0 {
                reject_result = null;
            } else {
                reject_result = arguments[0];
            }

            // Update promise state
            promise.error_result = reject_result;
            promise.errored = 1;

            // Process chained promises
            let len: i32 = len!(promises);
            while i < len {
                if ref_test!(promises[i], null) == 0 {
                    chained_promise = promises[i] as Promise;
                    evaluate_rejected(scope, reject_result, chained_promise);
                }
                i += 1;
            }

            return null;
        }

        fn Generator_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            // TODO: it looks like we may have to implement it:
            // https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/GeneratorFunction/GeneratorFunction
            return null;
        }

        fn AsyncGenerator_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            // TODO: implement it
            return null;
        }

        fn Promise_constructor(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            if !is_new_target(meta) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Promise constructor requires new")));
            }
            let resolve_func: Function;
            let reject_func: Function;
            let callback_arguments: JSArgs;
            let resolver: Function;
            let reject_args: JSArgs;
            let offset: i32 = data!("Promise resolver undefined is not a function");

            if len!(arguments) == 0 || !ref_test!(arguments[0], Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Promise resolver undefined is not a function")));
            }

            let arg1: anyref = arguments[0];
            let promise: Promise = create_new_promise();
            promise.own_prototype = fs_binary_prototype(meta, promise_prototype);
            resolve_func = new_function(global_scope as Scope, Promise_resolve, promise);
            reject_func = new_function(global_scope as Scope, Promise_reject, promise);
            callback_arguments = create_arguments_2(resolve_func, reject_func);

            try {
                resolver = arg1 as Function;
                call_function(resolver, null, callback_arguments, null);
            }
            catch(JSException, err: anyref) {
                reject_args = create_arguments_1(err);
                Promise_reject(scope, promise, reject_args, null);
            }

            return promise;
        }

        fn first_argument_or_null(arguments: JSArgs) -> anyref {
            if len!(arguments) > 0 {
                return arguments[0];
            }

            return null;
        }

        fn second_argument_or_null(arguments: JSArgs) -> anyref {
            if len!(arguments) > 1 {
                return arguments[1];
            }

            return null;
        }

        fn return_custom_generator_callback(callback: Function, return_value: anyref) -> anyref {
            let result: GeneratorResult = GeneratorResult {
                next_callback: callback,
                result: return_value,
                done: 0,
            };

            return result;
        }

        fn return_custom_generator_result(callback: Function, result_object: anyref) -> anyref {
            let result: GeneratorResult = GeneratorResult {
                next_callback: callback,
                result: result_object,
                done: 2,
            };

            return result;
        }

        fn fs_generator_result(value: anyref, done: i32) -> anyref {
            let result: Object = create_object();
            let done_value: i31ref;
            if done != 0 { done_value = 1 as i31ref; } else { done_value = 0 as i31ref; }
            set_property_value(result, data!("value"), value);
            set_property_value(result, data!("done"), done_value);
            return result;
        }

        fn return_generator_callback(return_value: anyref) -> anyref {
            let callback: Function = new_function(global_scope as Scope, empty_generator_callback, null);
            let result: GeneratorResult = GeneratorResult {
                next_callback: callback,
                result: return_value,
                done: 1,
            };

            return result;
        }

        fn empty_generator_callback(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let callback: Function = new_function(global_scope as Scope, empty_generator_callback, null);
            let result: GeneratorResult = GeneratorResult {
                next_callback: callback,
                result: null,
                done: 1,
            };

            return result;
        }

        // TODO: very similar to resolve_generator_callback, we could use this one but pass
        // null when needed
        fn resolve_custom_generator_callback(return_value: anyref, scope: Scope, resolve: Function, callback: Function) -> anyref {
            let generator: AsyncGenerator = get_variable(scope, -1) as AsyncGenerator;
            let result: Object = create_object();

            let done: i31ref = 0 as i31ref;
            set_property_value(result, data!("done"), done);
            set_property_value(result, data!("value"), return_value);

            generator.next_callback = callback;

            call_function(resolve, null, create_arguments_1(result), null);

            return null;
        }

        // TODO: very similar to resolve_empty_generator_callback, we could use this one but pass
        // null when needed
        fn resolve_generator_callback(return_value: anyref, scope: Scope, resolve: Function) -> anyref {
            let generator: AsyncGenerator = get_variable(scope, -1) as AsyncGenerator;
            let callback: Function = new_function(global_scope as Scope, empty_async_generator_callback, null);

            let result: Object = create_object();

            let done: i31ref = 1 as i31ref;
            set_property_value(result, data!("done"), done);
            set_property_value(result, data!("value"), return_value);

            generator.next_callback = callback;

            call_function(resolve, null, create_arguments_1(result), null);

            return null;
        }

        fn empty_async_generator_callback(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let resolve: Function = first_argument_or_null(arguments) as Function;
            return resolve_empty_generator_callback(scope, resolve);
        }

        fn resolve_empty_generator_callback(scope: Scope, resolve: Function) -> anyref {
            let generator: AsyncGenerator = get_variable(scope, -1) as AsyncGenerator;
            let callback: Function = new_function(global_scope as Scope, empty_async_generator_callback, null);

            let result: Object = create_object();

            let done: i31ref = 1 as i31ref;
            set_property_value(result, data!("done"), done);
            set_property_value(result, data!("value"), null);

            generator.next_callback = callback;

            call_function(resolve, null, create_arguments_1(result), null);

            return null;
        }

        fn create_arguments_0() -> JSArgs {
            let arguments: JSArgs = [null; 0];
            return arguments;
        }

        fn create_arguments_1(arg1: anyref) -> JSArgs {
            let arguments: JSArgs = [null; 1];
            arguments[0] = arg1;
            return arguments;
        }

        fn create_arguments_2(arg1: anyref, arg2: anyref) -> JSArgs {
            let arguments: JSArgs = [null; 2];
            arguments[0] = arg1;
            arguments[1] = arg2;
            return arguments;
        }

        fn create_arguments_3(arg1: anyref, arg2: anyref, arg3: anyref) -> JSArgs {
            let arguments: JSArgs = [null; 3];
            arguments[0] = arg1;
            arguments[1] = arg2;
            arguments[2] = arg3;
            return arguments;
        }

        fn create_generator(callback: Function, prototype: anyref) -> anyref {
            let instance_prototype: anyref = generator_prototype;
            if is_object(prototype) { instance_prototype = prototype; }
            let generator: Generator = Generator {
                properties: create_propertymap(),
                own_prototype: instance_prototype,
                next_callback: callback,
                executing: 0,
                started: 0,
                completed: 0,
            };
            return generator;
        }

        fn create_generator_from_current_function(callback: Function) -> anyref {
            let prototype: anyref = null;
            if !ref_test!(current_generator_function, null) {
                prototype = get_property_value(current_generator_function as Function, data!("prototype"));
            }
            return create_generator(callback, prototype);
        }

        fn create_async_generator(callback: Function) -> anyref {
            let generator: AsyncGenerator = AsyncGenerator {
                properties: create_propertymap(),
                own_prototype: async_generator_prototype,
                next_callback: callback,
            };
            set_property(generator, data!("constructor"), create_bare_property(global_async_generator_constructor as Function));
            return generator;
        }

        fn initialize_instance_prototype(instance: Object, prototype: anyref) {
            if is_object(prototype) {
                instance.own_prototype = prototype;
            } else {
                instance.own_prototype = global_object_prototype;
            }
        }

        fn constructor_result(returned: anyref, instance: Object) -> anyref {
            // An explicitly returned object keeps its own prototype. Primitive
            // returns are ignored, and the initialized instance is preserved.
            if is_object(returned) {
                return returned;
            }
            return instance;
        }

        fn return_new_instance_result(first: anyref, second: anyref, prototype: anyref, constructor: Function) -> anyref {
            let mut result: anyref;
            let object: Object;
            let promise: Promise;
            let array: Array;
            if is_object(first) {
                result = first;
            } else {
                result = second;
            }

            if ref_test!(result, Object) {
                object = result as Object;
                object.own_prototype = prototype;
                //set_property(object, data!("constructor"), create_bare_property(constructor));
            } else if ref_test!(result, ArgumentsObject) {
                (result as ArgumentsObject).own_prototype = prototype;
            } else if ref_test!(result, Promise) {
                promise = result as Promise;
                promise.own_prototype = prototype;
                //set_property(promise, data!("constructor"), create_bare_property(constructor));
            } else if ref_test!(result, Array) {
                array = result as Array;
                array.own_prototype = prototype;
                //set_property(array, data!("constructor"), create_bare_property(constructor));
            }

            return result;
        }

        fn convert_static_string_to_string(value: StaticString) -> String {
            let offset: i32 = value.offset;
            let length: i32 = value.length;
            let data: I32Array = [0; length];

            let i: i32 = 0;
            while i < length {
                data[i] = memory::<u16>[offset + (i * 2)];
                i += 1;
            }

            return String {
                data: data,
                length: length,
            };
        }

        fn add_static_strings(ptr1: i32, len1: i32, ptr2: i32, len2: i32) -> String {
            let total_length: i32 = len1 + len2;
            let string_data: I32Array = [0; total_length];
            let mut i: i32 = 0;

            // Copy first part
            while i < len1 {
                string_data[i] = memory::<u16>[ptr1 + (i * 2)];
                i += 1;
            }

            // Copy second part
            i = 0;
            while i < len2 {
                string_data[len1 + i] = memory::<u16>[ptr2 + (i * 2)];
                i += 1;
            }

            return String {
                data: string_data,
                length: total_length
            };
        }

        fn create_empty_string() -> String {
            return String {
                data: "",
                length: 0,
            };
        }

        fn add_static_string_to_string(str: String, ptr: i32, len: i32) -> String {
            let str_len: i32 = str.length;
            let string_data: I32Array = str.data;
            let total_length: i32 = str_len + len;
            let new_string_data: I32Array = [0; total_length];

            let mut i: i32 = 0;
            if fs_string_concat_enabled {
                array_copy(I32Array, I32Array, new_string_data, 0, string_data, 0, str_len);
            } else {
                while i < str_len {
                    new_string_data[i] = string_data[i];
                    i += 1;
                }
                i = 0;
            }
            while i < len {
                new_string_data[str_len + i] = memory::<u16>[ptr + (i * 2)];
                i += 1;
            }

            return String {
                data: new_string_data,
                length: total_length
            };
        }

        fn add_string_to_static_string(static_string: StaticString, str: String) -> String {
            let str_len: i32 = str.length;
            let string_data: I32Array = str.data;
            let static_string_length: i32 = static_string.length;
            let static_string_offset: i32 = static_string.offset;
            let total_length: i32 = str_len + static_string_length;
            let new_string_data: I32Array = [0; total_length];

            let mut i: i32 = 0;
            while i < static_string_length {
                new_string_data[i] = memory::<u16>[static_string_offset + (i * 2)];
                i += 1;
            }

            if fs_string_concat_enabled {
                array_copy(I32Array, I32Array, new_string_data, static_string_length, string_data, 0, str_len);
            } else {
                i = 0;
                while i < str_len {
                    new_string_data[i + static_string_length] = string_data[i];
                    i += 1;
                }
            }

            return String {
                data: new_string_data,
                length: total_length
            };
        }

        fn create_string_from_array(data: I32Array) -> String {
            return String {
                data: data,
                length: len!(data)
            };
        }

        fn create_propertymap() -> PropertyMap {
            let shape: Nullable<PropertyShape> = null;
            if fs_compact_properties_enabled { shape = fs_empty_property_shape; }
            return PropertyMap {
                key_filter: 0 as i64,
                entries: fs_empty_property_entries,
                size: 0,
                interner: null,
                identity: 0,
                shape: shape,
                values: fs_empty_property_values,
            };
        }

        fn create_property(value: anyref) -> Property {
            return Property {
                value: value,
                flags: PROPERTY_WRITABLE | PROPERTY_ENUMERABLE | PROPERTY_CONFIGURABLE,
                key: 0
            };
        }

        fn create_bare_property(value: anyref) -> Property {
            return Property { value: value, flags: 0, key: 0 };
        }

        // Object literal properties are created as own properties; unlike
        // assignment they do not invoke inherited setters. The compiler has
        // already performed ToPropertyKey before evaluating the value.
        // The noncomputed `__proto__: value` form is handled separately by
        // the parser/compiler as the literal's prototype setter.
        fn fs_set_literal_prototype(target: Object, prototype: anyref) {
            if is_null(prototype) || is_object(prototype) {
                target.own_prototype = prototype;
            }
        }

        fn fs_define_literal_named(target: Object, key: i32, value: anyref) {
            if fs_compact_store(target.properties, key, value) { return; }
            set_property(target, key, create_property(value));
        }

        fn fs_define_literal_property(target: Object, key: anyref, value: anyref) {
            if ref_test!(key, String) {
                let offset: i32 = get_data_offset_str((key as String).data);
                if offset != 0 { if fs_compact_store(target.properties, offset, value) { return; } }
            }
            let property: Property = create_property(value);
            if ref_test!(key, Symbol) { set_property_sym(target, key as Symbol, property); }
            else { set_property_str(target, key, property); }
        }

        // Method and accessor names come from the already-coerced property
        // key. Ordinary value properties must not rename existing functions.
        fn fs_literal_function_name(callable: Function, key: anyref, prefix: i32) {
            let name: Nullable<String> = null;
            if ref_test!(key, Symbol) {
                let description: Nullable<String> = (key as Symbol).description;
                if ref_test!(description, null) { name = create_empty_string(); }
                else { name = add_strings(add_strings(create_string_from_array("["), description as String), create_string_from_array("]")); }
            } else { name = key as String; }
            if prefix == 1 { name = add_strings(create_string_from_array("get "), name as String); }
            else if prefix == 2 { name = add_strings(create_string_from_array("set "), name as String); }
            let name_value: anyref = name;
            fs_set_function_name(callable, name_value);
        }

        fn fs_define_literal_method(target: Object, key: anyref, callable: Function) {
            fs_literal_function_name(callable, key, 0);
            callable.home_object = target;
            fs_define_literal_property(target, key, callable);
        }

        fn fs_define_literal_method_named(target: Object, key: i32, callable: Function) {
            fs_define_literal_method(target, offset_to_string(key), callable);
        }

        fn fs_define_literal_accessor(target: Object, key: anyref, callable: Function, is_set: i32) {
            fs_define_accessor(target, key, callable, is_set, 1);
        }

        fn fs_define_literal_accessor_named(target: Object, key: i32, callable: Function, is_set: i32) {
            fs_define_literal_accessor(target, offset_to_string(key), callable, is_set);
        }

        fn fs_define_class_method(target: anyref, key: anyref, callable: Function) {
            fs_literal_function_name(callable, key, 0);
            callable.home_object = target;
            let property: Property = Property { value: callable, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 };
            if ref_test!(key, Symbol) { set_property_sym(target, key as Symbol, property); }
            else { set_property_str(target, key, property); }
        }

        fn fs_define_class_accessor(target: anyref, key: anyref, callable: Function, is_set: i32) {
            fs_define_accessor(target, key, callable, is_set, 0);
        }

        fn fs_define_accessor(target: anyref, key: anyref, callable: Function, is_set: i32, enumerable: i32) {
            callable.home_object = target;
            if is_set { fs_literal_function_name(callable, key, 2); }
            else { fs_literal_function_name(callable, key, 1); }
            let flags: i32 = PROPERTY_CONFIGURABLE | PROPERTY_IS_GETTER | PROPERTY_IS_SETTER;
            if enumerable { flags = flags | PROPERTY_ENUMERABLE; }
            let previous: Nullable<Property> = null;
            if ref_test!(key, Symbol) { previous = get_own_property_sym(target, key as Symbol); }
            else { previous = get_own_property_str(target, key); }
            if !ref_test!(previous, null) {
                let old_property: Property = previous as Property;
                let old_value: anyref = old_property.value;
                if ref_test!(old_value, AccessorMethod) {
                    let accessor: AccessorMethod = old_value as AccessorMethod;
                    if is_set { accessor.set = callable; } else { accessor.get = callable; }
                    old_property.flags = flags;
                    return;
                }
            }
            let getter: Nullable<Function> = null;
            let setter: Nullable<Function> = null;
            if is_set { setter = callable; } else { getter = callable; }
            let property: Property = Property {
                value: AccessorMethod { get: getter, set: setter },
                flags: flags,
                key: 0
            };
            if ref_test!(key, Symbol) { set_property_sym(target, key as Symbol, property); }
            else { set_property_str(target, key, property); }
        }

        // TODO: this is almost the same as create_get_property, refactor
        fn create_get_property_str(value: anyref, target: anyref, name: String) -> Property {
            let property: Nullable<Property> = get_own_property_str(target, name);

            if ref_test!(property, null) {
                let new_property: Property = create_property(AccessorMethod {
                    get: value as Function,
                    set: null
                });
                new_property.flags = new_property.flags | PROPERTY_IS_GETTER;
                return new_property;
            } else {
                let existing_property: Property = property as Property;
                if !ref_test!(existing_property.value, AccessorMethod) {
                    existing_property.value = AccessorMethod { get: null, set: null };
                    existing_property.flags = PROPERTY_ENUMERABLE | PROPERTY_CONFIGURABLE;
                }
                let accessor: AccessorMethod = existing_property.value as AccessorMethod;
                accessor.get = value as Function;
                // TODO: check if the existing property is a getter, otherwise we need to throw an
                // error
                existing_property.flags = existing_property.flags | PROPERTY_IS_GETTER;
                return existing_property;
            }

            throw!(JSException, 54545454 as i31ref);
        }

        fn create_get_property(value: anyref, target: anyref, name: i32) -> Property {
            let property: Nullable<Property> = get_own_property(target, name);

            if ref_test!(property, null) {
                let new_property: Property = create_property(AccessorMethod {
                    get: value as Function,
                    set: null
                });
                new_property.flags = new_property.flags | PROPERTY_IS_GETTER;
                return new_property;
            } else {
                let existing_property: Property = property as Property;
                if !ref_test!(existing_property.value, AccessorMethod) {
                    existing_property.value = AccessorMethod { get: null, set: null };
                    existing_property.flags = PROPERTY_ENUMERABLE | PROPERTY_CONFIGURABLE;
                }
                let accessor: AccessorMethod = existing_property.value as AccessorMethod;
                accessor.get = value as Function;
                // TODO: check if the existing property is a getter, otherwise we need to throw an
                // error
                existing_property.flags = existing_property.flags | PROPERTY_IS_GETTER;
                return existing_property;
            }

            throw!(JSException, 54545454 as i31ref);
        }

        // TODO: this is almost the same as create_set_property, refactor
        fn create_set_property_str(value: anyref, target: anyref, name: String) -> Property {
            let property: Nullable<Property> = get_own_property_str(target, name);

            if ref_test!(property, null) {
                let new_property: Property = create_property(AccessorMethod {
                    get: null,
                    set: value as Function
                });
                new_property.flags = new_property.flags | PROPERTY_IS_SETTER;
                return new_property;
            } else {
                let existing_property: Property = property as Property;
                if !ref_test!(existing_property.value, AccessorMethod) {
                    existing_property.value = AccessorMethod { get: null, set: null };
                    existing_property.flags = PROPERTY_ENUMERABLE | PROPERTY_CONFIGURABLE;
                }
                let accessor: AccessorMethod = existing_property.value as AccessorMethod;
                accessor.set = value as Function;
                // TODO: check if the existing property is a getter, otherwise we need to throw an
                // error
                existing_property.flags = existing_property.flags | PROPERTY_IS_SETTER;
                return existing_property;
            }

            throw!(JSException, 4545454 as i31ref);
        }


        fn create_set_property(value: anyref, target: anyref, name: i32) -> Property {
            let property: Nullable<Property> = get_own_property(target, name);

            if ref_test!(property, null) {
                let new_property: Property = create_property(AccessorMethod {
                    get: null,
                    set: value as Function
                });
                new_property.flags = new_property.flags | PROPERTY_IS_SETTER;
                return new_property;
            } else {
                let existing_property: Property = property as Property;
                if !ref_test!(existing_property.value, AccessorMethod) {
                    existing_property.value = AccessorMethod { get: null, set: null };
                    existing_property.flags = PROPERTY_ENUMERABLE | PROPERTY_CONFIGURABLE;
                }
                let accessor: AccessorMethod = existing_property.value as AccessorMethod;
                accessor.set = value as Function;
                // TODO: check if the existing property is a getter, otherwise we need to throw an
                // error
                existing_property.flags = existing_property.flags | PROPERTY_IS_SETTER;
                return existing_property;
            }

            throw!(JSException, 4545454 as i31ref);
        }

        fn create_property_function(scope: Scope, function: JSFunc, this: anyref) -> Property {
            let callable: Function = new_function(scope, function, this);
            callable.builtin = 3;
            return Property {
                value: callable,
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            };
        }

        fn fs_named_builtin(callable: Function, name: i32, arity: i32) -> Function {
            callable.builtin = 3;
            // Non-constructible builtins must not lazily acquire a .prototype.
            callable.properties = create_propertymap();
            set_property(callable, data!("length"), Property { value: new_number(arity as f64), flags: PROPERTY_CONFIGURABLE, key: 0 });
            // Function own-key order places the non-enumerable length before
            // name. Property-map insertion order is observable through
            // Object.getOwnPropertyNames, so materialize them in spec order.
            set_property(callable, data!("name"), Property { value: ToString(offset_to_string(name)), flags: PROPERTY_CONFIGURABLE, key: 0 });
            return callable;
        }

        // Bit 0 distinguishes builtin receiver handling; bit 1 records that
        // the function lacks [[Construct]], and bit 2 marks promise resolving
        // functions whose metadata is materialized on first reflection. Bit 3
        // marks builtins which must not acquire a lazy prototype property.
        // Reusing the existing i32 avoids increasing every Function allocation.
        fn fs_nonconstructible(function: Function) -> Function {
            function.builtin = function.builtin | 2;
            return function;
        }

        // Arrow, async, and ordinary method functions are not constructors and
        // have no own prototype. Generator functions remain nonconstructible
        // but do have one, so this must be separate from fs_nonconstructible.
        fn fs_nonconstructible_without_prototype(function: Function) -> Function {
            function.builtin = function.builtin | 2 | 8;
            return function;
        }

        // Async functions are callable but inherit from the distinct
        // %AsyncFunction.prototype% intrinsic. Keep the per-function cost to
        // one prototype assignment and the existing constructibility bits.
        fn fs_async_function(function: Function) -> Function {
            function.own_prototype = async_function_prototype;
            function.builtin = function.builtin | 2 | 8;
            return function;
        }

        // Generator functions are non-constructible but retain an own writable
        // prototype object, whose instances inherit from %GeneratorPrototype%.
        // Bit 30 is reserved for this internal function kind. Lazy arities
        // occupy only bits 6..29; keeping this marker out of that field lets
        // every common arity preserve generator invocation semantics.
        fn fs_generator_function(function: Function) -> Function {
            function.builtin = function.builtin | 2 | (1 << 30);
            function.own_prototype = generator_function_prototype;
            return function;
        }

        fn fs_constructible_property(property: Property) -> Property {
            let function: Function = property.value as Function;
            function.builtin = function.builtin & 1;
            return property;
        }

        fn fs_require_constructor(value: anyref) -> Function {
            if !ref_test!(value, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Value is not a constructor")));
            }
            let function: Function = value as Function;
            if function.builtin & 2 != 0 {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Value is not a constructor")));
            }
            return function;
        }

        fn fs_is_constructor(value: anyref) -> i32 {
            if !ref_test!(value, Function) { return 0; }
            let function: Function = value as Function;
            return (function.builtin & 2 == 0) as i32;
        }

        // Direct new on a bound constructor delegates allocation to the
        // target; a bound function's own prototype property is irrelevant.
        fn fs_constructor_prototype(function: Function) -> anyref {
            let target: Function = fs_unwrap_bound_constructor(function);
            return get_property_value(target, data!("prototype"));
        }

        fn fs_reflect_new_target_prototype(target: Function, new_target: Function) -> anyref {
            if target == new_target { return fs_constructor_prototype(new_target); }
            return get_property_value(new_target, data!("prototype"));
        }

        fn fs_unwrap_bound_constructor(function: Function) -> Function {
            let target: Function = function;
            while target.builtin & 16 != 0 {
                let entries: EntriesArray = target.scope.entries;
                target = (entries[0] as BoundFunctionRecord).target;
            }
            return target;
        }

        fn fs_same_constructor(left: Function, right: Function) -> i32 {
            return (left == right) as i32;
        }

        fn fs_is_error_constructor(constructor: Function) -> i32 {
            return constructor == fs_error_constructor as Function ||
                constructor == fs_reference_error_constructor as Function ||
                constructor == fs_type_error_constructor as Function ||
                constructor == fs_range_error_constructor as Function ||
                constructor == fs_syntax_error_constructor as Function ||
                constructor == fs_eval_error_constructor as Function ||
                constructor == fs_uri_error_constructor as Function ||
                constructor == fs_aggregate_error_constructor as Function ||
                constructor == fs_suppressed_error_constructor as Function;
        }

        fn fs_is_intrinsic_constructor(constructor: Function) -> i32 {
            return constructor == fs_object_constructor as Function ||
                constructor == fs_function_constructor as Function ||
                constructor == fs_array_constructor as Function ||
                constructor == fs_number_constructor as Function ||
                constructor == fs_boolean_constructor as Function ||
                constructor == fs_string_constructor as Function ||
                constructor == fs_promise_constructor as Function ||
                fs_is_error_constructor(constructor) ||
                constructor == fs_disposable_stack_constructor as Function ||
                constructor == fs_arraybuffer_constructor as Function ||
                constructor == fs_dataview_constructor as Function ||
                constructor == fs_typedarray_constructor as Function ||
                constructor == fs_uint8array_constructor as Function ||
                constructor == fs_int8array_constructor as Function ||
                constructor == fs_uint16array_constructor as Function ||
                constructor == fs_int16array_constructor as Function ||
                constructor == fs_uint32array_constructor as Function ||
                constructor == fs_int32array_constructor as Function ||
                constructor == fs_float32array_constructor as Function ||
                constructor == fs_float64array_constructor as Function ||
                constructor == fs_bigint64array_constructor as Function ||
                constructor == fs_biguint64array_constructor as Function ||
                constructor == fs_uint8clampedarray_constructor as Function;
        }

        // Ordinary user functions fall back to Object.prototype when
        // newTarget.prototype is not an object. Supported intrinsic
        // constructors have their own specification default prototype.
        fn fs_intrinsic_default_prototype(constructor: Function) -> anyref {
            if constructor == fs_object_constructor as Function { return global_object_prototype; }
            if constructor == fs_function_constructor as Function { return global_function_prototype; }
            if constructor == fs_array_constructor as Function { return global_array_prototype; }
            if constructor == fs_number_constructor as Function { return global_number_prototype; }
            if constructor == fs_boolean_constructor as Function { return global_boolean_prototype; }
            if constructor == fs_string_constructor as Function { return global_string_prototype; }
            if constructor == fs_promise_constructor as Function { return promise_prototype; }
            if constructor == fs_error_constructor as Function { return fs_error_prototype; }
            if constructor == fs_reference_error_constructor as Function { return fs_reference_error_prototype; }
            if constructor == fs_type_error_constructor as Function { return fs_type_error_prototype; }
            if constructor == fs_range_error_constructor as Function { return fs_range_error_prototype; }
            if constructor == fs_syntax_error_constructor as Function { return fs_syntax_error_prototype; }
            if constructor == fs_eval_error_constructor as Function { return fs_eval_error_prototype; }
            if constructor == fs_uri_error_constructor as Function { return fs_uri_error_prototype; }
            if constructor == fs_aggregate_error_constructor as Function { return fs_aggregate_error_prototype; }
            if constructor == fs_suppressed_error_constructor as Function { return fs_suppressed_error_prototype; }
            if constructor == fs_disposable_stack_constructor as Function { return global_disposable_stack_prototype; }
            if constructor == fs_async_disposable_stack_constructor as Function { return global_async_disposable_stack_prototype; }
            if constructor == fs_arraybuffer_constructor as Function { return global_arraybuffer_prototype; }
            if constructor == fs_dataview_constructor as Function { return global_dataview_prototype; }
            if constructor == fs_typedarray_constructor as Function { return global_typedarray_prototype; }
            if constructor == fs_uint8array_constructor as Function { return global_uint8array_prototype; }
            if constructor == fs_int8array_constructor as Function { return global_int8array_prototype; }
            if constructor == fs_uint16array_constructor as Function { return global_uint16array_prototype; }
            if constructor == fs_int16array_constructor as Function { return global_int16array_prototype; }
            if constructor == fs_uint32array_constructor as Function { return global_uint32array_prototype; }
            if constructor == fs_int32array_constructor as Function { return global_int32array_prototype; }
            if constructor == fs_float32array_constructor as Function { return global_float32array_prototype; }
            if constructor == fs_float64array_constructor as Function { return global_float64array_prototype; }
            if constructor == fs_bigint64array_constructor as Function { return global_bigint64array_prototype; }
            if constructor == fs_biguint64array_constructor as Function { return global_biguint64array_prototype; }
            if constructor == fs_uint8clampedarray_constructor as Function { return global_uint8clampedarray_prototype; }
            return global_object_prototype;
        }

        fn create_object() -> Object {
            return Object {
                properties: create_propertymap(),
                own_prototype: global_object_prototype,
                value: null,
                // interned: create_intern_map(),
            };
        }

        fn create_object_literal(capacity: i32) -> Object {
            let properties: PropertyMap = create_propertymap();
            // A literal supplies an upper bound on its own property count.
            // Empty literals retain the shared zero-length entries array.
            if !ref_test!(properties.shape, null) && capacity <= 16 {
                if capacity != 0 { properties.values = [null; capacity]; }
            } else {
                fs_materialize_propertymap(properties);
                if capacity != 0 { properties.entries = [null; capacity]; }
            }
            return Object {
                properties: properties,
                own_prototype: global_object_prototype,
                value: null,
            };
        }

        fn create_interner() -> Interner {
            return Interner {
                entries: fs_empty_interned_strings,
                length: 0,
                // interner offsets are negative, to make them different from memory offsets
                current_offset: -1,
                sym_entries: fs_empty_symbol_entries,
                sym_size: 0,
                private_brands: fs_empty_private_brands,
            };
        }

        fn create_array(size: i32) -> Array {
            let empty: i31ref = 3 as i31ref;
            let elements: AnyrefArray = fs_empty_array_elements;
            if size != 0 { elements = [empty; size | 3]; }
            return Array {
                array: elements,
                length: size,
                length_writable: 1,
                properties: null,
                own_prototype: global_array_prototype
            };
        }

        // Named properties are uncommon on dense arrays and native promises.
        // Reads can observe an absent map; only mutation or identity hashing
        // needs to materialize one. Never share a mutable empty map.
        fn fs_array_properties(value: Array) -> PropertyMap {
            if ref_test!(value.properties, null) { value.properties = create_propertymap(); }
            return value.properties as PropertyMap;
        }

        // Named properties are uncommon on dense arrays and native promises.
        // Reads can observe an absent map; only mutation or identity hashing
        // needs to materialize one. Never share a mutable empty map.
        fn fs_promise_properties(value: Promise) -> PropertyMap {
            if ref_test!(value.properties, null) { value.properties = create_propertymap(); }
            return value.properties as PropertyMap;
        }

        fn fs_function_with_strict(function: Function, strict: i32) -> Function {
            function.strict = strict;
            return function;
        }

        // Store common arities in the existing function flags so ordinary
        // closures allocate nothing until their properties are observed.
        // Bit 5 marks packed arity; bits 6..29 carry its nonnegative value.
        // Bit 30 is reserved for generator functions. The rare larger arity
        // uses a property map and bit 6 as a deferred prototype marker, with
        // bit 5 clear to disambiguate the encoding.
        fn fs_function_with_length(function: Function, length: i32) -> Function {
            if length <= 16777215 {
                function.builtin = function.builtin | 32 | (length << 6);
            } else {
                let properties: PropertyMap = create_propertymap();
                propertymap_set(properties, data!("length"), Property { value: new_number(length as f64), flags: PROPERTY_CONFIGURABLE, key: 0 });
                propertymap_set(properties, data!("name"), Property { value: new_static_string(data!(""), 0), flags: PROPERTY_CONFIGURABLE, key: 0 });
                function.properties = properties;
                function.builtin = function.builtin | 64;
            }
            return function;
        }

        // Promise.finally's value and throw thunks are anonymous
        // nonconstructors with a lazily reflected zero length.
        fn fs_promise_finally_zero_callback(function: Function) {
            function.builtin = (function.builtin & 63) | 2 | 4 | 8 | 32;
        }

        fn new_function(scope: Scope, function: JSFunc, this: anyref) -> Function {
            return Function {
                scope: scope,
                func: function,
                this: this,
                home_object: null,
                properties: null,
                own_prototype: global_function_prototype,
                builtin: 0,
                strict: 0,
            };
        }

        // Calls need only code, scope and receiver. Create the property map and
        // constructor prototype on the first property observation or mutation.
        // Publish the map first and use raw maps to avoid recursive lookup.
        fn fs_function_properties(function: Function) -> PropertyMap {
            if !ref_test!(function.properties, PropertyMap) {
                let lazy_name: anyref = function.properties;
                let properties: PropertyMap = create_propertymap();
                function.properties = properties;
                if function.builtin & 32 != 0 {
                    let length: i32 = (function.builtin >> 6) & 16777215;
                    propertymap_set(properties, data!("length"), Property { value: new_number(length as f64), flags: PROPERTY_CONFIGURABLE, key: 0 });
                } else if function.builtin & 4 != 0 {
                    propertymap_set(properties, data!("length"), Property { value: new_number(1.0), flags: PROPERTY_CONFIGURABLE, key: 0 });
                }
                let function_name: anyref = new_static_string(data!(""), 0);
                if !ref_test!(lazy_name, null) { function_name = lazy_name; }
                propertymap_set(properties, data!("name"), Property { value: function_name, flags: PROPERTY_CONFIGURABLE, key: 0 });
                if function.builtin & (1 << 30) != 0 {
                    let prototype: Object = create_object();
                    prototype.own_prototype = generator_prototype as Object;
                    propertymap_set(properties, data!("prototype"), Property { value: prototype, flags: PROPERTY_WRITABLE, key: 0 });
                } else if function.builtin & 4 == 0 && function.builtin & 8 == 0 {
                    let prototype: Object = create_object();
                    propertymap_set(properties, data!("prototype"), Property { value: prototype, flags: PROPERTY_WRITABLE, key: 0 });
                    let constructor_flags: i32 = PROPERTY_WRITABLE | PROPERTY_ENUMERABLE | PROPERTY_CONFIGURABLE;
                    if function.builtin & 2 == 0 { constructor_flags = PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE; }
                    propertymap_set(prototype.properties, data!("constructor"), Property { value: function, flags: constructor_flags, key: 0 });
                }
            }
            if function.builtin & 32 == 0 && function.builtin & 64 != 0 {
                function.builtin = function.builtin & -65;
                if function.builtin & 8 == 0 {
                    let properties: PropertyMap = function.properties as PropertyMap;
                    let prototype: Object = create_object();
                    if function.builtin & (1 << 30) != 0 {
                        prototype.own_prototype = generator_prototype as Object;
                        propertymap_set(properties, data!("prototype"), Property { value: prototype, flags: PROPERTY_WRITABLE, key: 0 });
                    } else {
                        propertymap_set(properties, data!("prototype"), Property { value: prototype, flags: PROPERTY_WRITABLE, key: 0 });
                        let constructor_flags_deferred: i32 = PROPERTY_WRITABLE | PROPERTY_ENUMERABLE | PROPERTY_CONFIGURABLE;
                        if function.builtin & 2 == 0 { constructor_flags_deferred = PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE; }
                        propertymap_set(prototype.properties, data!("constructor"), Property { value: function, flags: constructor_flags_deferred, key: 0 });
                    }
                }
            }
            return function.properties as PropertyMap;
        }

        fn fs_promise_resolver(function: Function) {
            let properties: anyref = function.properties;
            if ref_test!(properties, PropertyMap) {
                // Metadata may have been reflected before the internal marker
                // is applied. Update the existing name value in place so its
                // descriptor and map identity remain intact.
                let map: PropertyMap = properties as PropertyMap;
                let name: Nullable<Property> = propertymap_get(map, data!("name"));
                let empty_name: StaticString;
                if ref_test!(fs_empty_function_name, null) {
                    fs_empty_function_name = new_static_string(data!(""), 0);
                }
                empty_name = fs_empty_function_name as StaticString;
                if ref_test!(name, null) {
                    propertymap_set(map, data!("name"), Property { value: empty_name, flags: PROPERTY_CONFIGURABLE, key: 0 });
                } else {
                    (name as Property).value = empty_name;
                }
                // A reflected ordinary function may already have gained a
                // prototype map entry before this internal marker is applied.
                propertymap_delete(map, data!("prototype"));
            } else {
                // The non-map representation is either null or the inferred
                // name itself. Null tells lazy materialization to use "".
                function.properties = null;
            }
            function.builtin = function.builtin | 14;
        }

        // NamedEvaluation for anonymous definitions in identifier assignments.
        // The caller has already evaluated the reference and RHS; this updates
        // the created function's configurable, non-writable name property.
        fn fs_set_function_name(value: anyref, name: anyref) -> anyref {
            if !ref_test!(value, Function) { return value; }
            let function: Function = value as Function;
            if !ref_test!(function.properties, PropertyMap) {
                function.properties = name;
                return function;
            }
            fs_function_properties(function);
            let name_key: anyref = offset_to_string(data!("name"));
            let inferred_name: anyref = name;
            if !fs_apply_property_descriptor(
                function, name_key,
                1, 0,
                1, 1,
                1, inferred_name,
                1, 0,
                0, null,
                0, null,
            ) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot set function name")));
            }
            return function;
        }

        fn fs_define_class_static_field(target: Function, name: i32, value: anyref) {
            let key: anyref = offset_to_string(name);
            if !fs_apply_property_descriptor(
                target, key,
                1, 1,
                1, 1,
                1, value,
                1, 1,
                0, null,
                0, null,
            ) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot define class static field")));
            }
        }

        fn fs_define_class_static_field_str(target: Function, name: anyref, value: anyref) {
            if !fs_apply_property_descriptor(
                target, name,
                1, 1,
                1, 1,
                1, value,
                1, 1,
                0, null,
                0, null,
            ) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot define class static field")));
            }
        }

        fn fs_define_class_field(target: anyref, name: anyref, value: anyref) {
            if !fs_apply_property_descriptor(
                target, name,
                1, 1,
                1, 1,
                1, value,
                1, 1,
                0, null,
                0, null,
            ) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot define class field")));
            }
        }

        fn fs_define_class_method_named(target: anyref, name: i32, callable: Function) {
            fs_define_class_method(target, offset_to_string(name), callable);
        }

        fn fs_define_class_private_method(target: anyref, name: i32, callable: Function) {
            callable.home_object = target;
            set_property_value(target, name, callable);
        }

        fn fs_set_function_home_object(callable: Function, home_object: anyref) -> Function {
            callable.home_object = home_object;
            return callable;
        }

        fn fs_set_function_execution_context(callable: Function, home_object: anyref) -> Function {
            callable.home_object = home_object;
            // Generated lexical and suspension callbacks execute the source
            // function's body. Preserve its strict receiver semantics as
            // well as its [[HomeObject]] when they are invoked later.
            callable.strict = global_strict_mode;
            return callable;
        }

        fn fs_define_class_accessor_named(target: anyref, name: i32, callable: Function, is_set: i32) {
            fs_define_class_accessor(target, offset_to_string(name), callable, is_set);
        }

        fn new_number(number: f64) -> Number {
            return Number {
                value: number
            };
        }

        fn new_boolean(bool: i32) -> i31ref {
            return bool as i31ref;
        }

        fn cast_ref_to_i32_bool(arg: anyref) -> i32 {
            // Branches need an i32, not a boxed Boolean followed by another
            // truthiness conversion. Test the immediate representation once:
            // false is 0, true is 1 and null is 2. Other private sentinels keep
            // their existing truthy behavior.
            if ref_test!(arg, null) { return 0; }
            if ref_test!(arg, i31ref) {
                let immediate: i32 = (arg as i31ref) as i32;
                return immediate != 0 && immediate != 2;
            }
            if ref_test!(arg, Number) {
                let number: f64 = (arg as Number).value;
                return number != 0.0 && number == number;
            }
            if ref_test!(arg, String) {
                return (arg as String).length != 0;
            }
            if ref_test!(arg, StaticString) {
                return (arg as StaticString).length != 0;
            }
            if ref_test!(arg, BigInt) {
                let digits: I32Array = (arg as BigInt).digits;
                return len!(digits) != 0;
            }
            return 1;
        }

        fn new_static_string(offset: i32, length: i32) -> StaticString {
            return StaticString {
                offset: offset,
                length: length
            };
        }

        fn new_scope(parent: Nullable<Scope>) -> Scope {
            return Scope {
                parent: parent,
                entries: fs_empty_scope_entries,
                size: 0,
            };
        }

        fn extract_parent_scope(scope: Scope) -> Scope {
            return scope.parent as Scope;
        }

        fn assign_variable(scope: Scope, name: i32, value: anyref) {
            let mut current_scope: Nullable<Scope> = scope;
            let slot: i32;
            let flags: i32;

            while !ref_test!(current_scope, null) {
                slot = variablemap_get(current_scope as Scope, name);
                if slot >= 0 {
                    if !fs_binding_present(current_scope as Scope, slot, name) { slot = -1; }
                }
                if slot < 0 {
                    current_scope = current_scope.parent;
                } else {
                    flags = fs_scope_flags(current_scope as Scope, slot);
                    if flags & (VARIABLE_LET | VARIABLE_CONST | VARIABLE_PARAM) != 0 && fs_scope_uninitialized(current_scope as Scope, slot) {
                        throw!(JSException, create_reference_error(name));
                    }
                    if flags & VARIABLE_CONST != 0 {
                        throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Assignment to constant binding")));
                    }
                    fs_scope_write(current_scope as Scope, slot, value);
                    return;
                }
            }

            // The object component of the global environment can provide a
            // binding without an entry in the declarative scope table.
            if !ref_test!(global_this, null) {
                if !ref_test!(get_property(global_this, name), null) {
                    set_property_value(global_this, name, value);
                    return;
                }
            }
            if global_strict_mode == 0 {
                set_property_value(global_this, name, value);
            } else {
                throw!(JSException, create_error(data!("ReferenceError"), ToString(offset_to_string(name))));
            }
        }

        // A Reference remembers its environment before RHS evaluation. Never
        // resolve an originally missing identifier again after RHS side effects.
        fn fs_resolve_binding(scope: Scope, name: i32) -> Nullable<Scope> {
            let current: Nullable<Scope> = scope;
            while !ref_test!(current, null) {
                let slot: i32 = variablemap_get(current as Scope, name);
                if slot >= 0 { if fs_binding_present(current as Scope, slot, name) { return current; } }
                current = current.parent;
            }
            if !ref_test!(global_this, null) {
                if !ref_test!(get_property(global_this, name), null) { return global_scope; }
            }
            return null;
        }

        fn fs_get_binding_reference(scope: Nullable<Scope>, name: i32) -> anyref {
            if ref_test!(scope, null) { throw!(JSException, create_reference_error(name)); }
            return get_variable(scope as Scope, name);
        }

        fn fs_put_binding_reference(scope: Nullable<Scope>, name: i32, value: anyref) {
            if ref_test!(scope, null) {
                if global_strict_mode != 0 { throw!(JSException, create_reference_error(name)); }
                set_property_value(global_this, name, value);
                return;
            }
            assign_variable(scope as Scope, name, value);
        }

        fn delete_variable(scope: Scope, name: i32) {
            variablemap_delete(scope, name);
        }

        // Identifier names are already interned; use the global object's own
        // descriptor directly rather than allocating and coercing a string.
        fn fs_delete_global_binding(name: i32) -> i31ref {
            let property: Nullable<Property> = get_own_property(global_this, name);
            if !ref_test!(property, null) {
                if (property as Property).flags & PROPERTY_CONFIGURABLE == 0 { return 0 as i31ref; }
                delete_property(global_this, name);
            }
            return 1 as i31ref;
        }

        // Delete an identifier reference without reading its value. Local and
        // global lexical bindings are not deletable; object-backed global
        // bindings follow their property's configurable attribute.
        fn fs_delete_identifier(scope: Scope, name: i32) -> i31ref {
            let current: Nullable<Scope> = scope;
            while !ref_test!(current, null) {
                let owner: Scope = current as Scope;
                let slot: i32 = variablemap_get(owner, name);
                if slot >= 0 {
                    if fs_binding_present(owner, slot, name) {
                        let flags: i32 = fs_scope_flags(owner, slot);
                        if owner == (global_scope as Scope) && flags & VARIABLE_GLOBAL_OBJECT != 0 {
                            let result: i31ref = fs_delete_global_binding(name);
                            if (result as i32) != 0 { variablemap_delete(owner, name); }
                            return result;
                        }
                        return 0 as i31ref;
                    }
                }
                current = owner.parent;
            }
            if !ref_test!(global_this, null) {
                if !ref_test!(get_property(global_this, name), null) {
                    return fs_delete_global_binding(name);
                }
            }
            return 1 as i31ref;
        }

        // this is a dummy function that I will use to figure out where does the arguments
        // definitions end
        fn arguments_declared() {}

        // Marker used by async lowering after the optional arguments object is installed.
        fn async_function_start() {}

        // Marker consumed by the hoisting pass for a separate variable
        // environment following a non-simple parameter list.
        fn fs_body_variable_scope() {}

        fn declare_arguments(scope: Scope, arguments: JSArgs, unmapped: i32) {
            declare_variable(scope, data!("arguments"), fs_arguments_object(arguments, unmapped), VARIABLE_PARAM);
        }

        fn fs_arguments_object(arguments: JSArgs, unmapped: i32) -> ArgumentsObject {
            // Native callees may reuse their JSArgs buffer after returning.
            // Snapshot the references, not the values they point to.
            let length: i32 = len!(arguments);
            let values: JSArgs = [null; length];
            let callee: Nullable<Function> = null;
            if unmapped == 0 { callee = current_function; }
            array_copy(JSArgs, JSArgs, values, 0, arguments, 0, length);
            return ArgumentsObject {
                values: values,
                // The callee descriptor is uncommon, so defer both its
                // descriptor and the rest of the ordinary property map.
                properties: null,
                own_prototype: global_object_prototype,
                callee: callee,
                unmapped: unmapped,
            };
        }

        fn fs_throw_type_error(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Restricted arguments property")));
        }

        fn fs_arguments_properties(object: ArgumentsObject) -> PropertyMap {
            if !ref_test!(object.properties, null) { return object.properties as PropertyMap; }
            let values: JSArgs = object.values as JSArgs;
            let length: i32 = len!(values);
            let map: PropertyMap = create_propertymap();
            fs_materialize_propertymap(map);
            map.entries = [null; length + 2];
            // Arbitrary named lookup may already have set this global. Creating
            // index names must not replace the name the caller is looking up.
            let lookup: Nullable<String> = current_string_lookup;
            let i: i32 = 0;
            let name: i32;
            while i < length {
                if fs_small_index_offset != 0 && i < 32 {
                    name = memory[fs_small_index_offset + i * 4];
                } else {
                    let text: String = NumberToString(new_number(i as f64), 10);
                    name = get_data_offset_str(text.data);
                    if name == 0 { current_string_lookup = text; }
                }
                // Initial own data properties must not invoke prototype setters.
                propertymap_set(map, name, create_property(values[i]));
                i += 1;
            }
            propertymap_set(map, data!("length"), Property {
                value: new_number(length as f64),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0,
            });
            if object.unmapped != 0 {
                propertymap_set(map, data!("callee"), Property {
                    value: fs_throw_type_error_accessor as AccessorMethod,
                    flags: PROPERTY_IS_GETTER | PROPERTY_IS_SETTER,
                    key: 0,
                });
            } else {
                propertymap_set(map, data!("callee"), Property {
                    value: object.callee,
                    flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                    key: 0,
                });
            }
            // Arguments objects own the intrinsic Array iterator even though
            // their prototype is Object.prototype. Keep it in the lazily
            // materialized map so ordinary argument reads retain the compact
            // snapshot representation until reflection or another property
            // operation needs descriptors.
            propertymap_set_sym(map, symbol_iterator as Symbol, Property {
                value: global_array_values as Function,
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0,
            });
            current_string_lookup = lookup;
            object.properties = map;
            object.values = null;
            return map;
        }

        fn fs_binding_key(metadata: anyref) -> i32 {
            if ref_test!(metadata, i31ref) {
                return ((metadata as i31ref as i32) >> 5) & 67108863;
            }
            return (metadata as BindingMetadata).key;
        }

        fn fs_binding_flags(metadata: anyref) -> i32 {
            if ref_test!(metadata, i31ref) {
                return (metadata as i31ref as i32) & 31;
            }
            return (metadata as BindingMetadata).flags;
        }

        fn fs_binding_metadata(key: i32, flags: i32) -> anyref {
            if key >= 0 && key <= 67108863 && flags >= 0 && flags <= 31 {
                return ((key << 5) | flags) as i31ref;
            }
            return BindingMetadata { flags: flags, key: key };
        }

        fn fs_scope_flags(scope: Scope, slot: i32) -> i32 {
            let entries: EntriesArray = scope.entries;
            return fs_binding_flags(entries[slot * 2]);
        }

        fn fs_binding_present(scope: Scope, slot: i32, name: i32) -> i32 {
            if scope == (global_scope as Scope) && fs_scope_flags(scope, slot) & VARIABLE_GLOBAL_OBJECT != 0 {
                if ref_test!(global_this, null) { return 0; }
                return !ref_test!(get_property(global_this, name), null);
            }
            return 1;
        }

        fn fs_scope_read(scope: Scope, slot: i32) -> anyref {
            let entries: EntriesArray = scope.entries;
            // Reuse the loaded value on this hot path rather than calling a
            // helper which would reload the scope and entry for every read.
            let value: anyref = entries[slot * 2 + 1];
            if !ref_test!(value, null) {
                if ref_test!(value, i31ref) {
                    if (value as i31ref) == (4 as i31ref) {
                        throw!(JSException, create_reference_error(fs_binding_key(entries[slot * 2])));
                    }
                }
            }
            if scope == (global_scope as Scope) {
                let flags: i32 = fs_binding_flags(entries[slot * 2]);
                if flags & (VARIABLE_VAR | VARIABLE_FUNC | VARIABLE_GLOBAL_OBJECT) != 0 && !ref_test!(global_this, null) {
                    let name: i32 = fs_binding_key(entries[slot * 2]);
                    let property: Nullable<Property> = get_property(global_this, name);
                    if !ref_test!(property, null) { return get_value_of_property(property, global_this); }
                }
            }
            return value;
        }

        // Values 0/1 represent booleans, 2 null, and 3 an array hole. This
        // private i31 value is never exposed to JS: reads and writes check it.
        fn fs_scope_uninitialized(scope: Scope, slot: i32) -> i32 {
            let entries: EntriesArray = scope.entries;
            let value: anyref = entries[slot * 2 + 1];
            if ref_test!(value, null) { return 0; }
            if ref_test!(value, i31ref) { return (value as i31ref) == (4 as i31ref); }
            return 0;
        }

        fn fs_predeclare_lexical(scope: Scope, name: i32, var_flag: i32) {
            if variablemap_get(scope, name) >= 0 {
                throw!(JSException, create_error(data!("SyntaxError"), create_string_from_array("Duplicate lexical declaration")));
            }
            let uninitialized: i31ref = 4 as i31ref;
            variablemap_set(scope, fs_binding_metadata(name, var_flag), uninitialized);
        }

        // Script entry validates every lexical name before mutating the global
        // record, including nonconfigurable object properties without reading
        // their values or invoking accessors.
        fn fs_validate_global_lexical(scope: Scope, name: i32) {
            let existing: i32 = variablemap_get(scope, name);
            if existing >= 0 {
                let flags: i32 = fs_scope_flags(scope, existing);
                if flags & VARIABLE_GLOBAL_OBJECT == 0 || flags & VARIABLE_GLOBAL_DECLARED != 0 {
                    throw!(JSException, create_error(data!("SyntaxError"), create_string_from_array("Duplicate global declaration")));
                }
            }
            if !ref_test!(global_this, null) {
                let property: Nullable<Property> = get_own_property(global_this, name);
                if !ref_test!(property, null) {
                    if (property as Property).flags & PROPERTY_CONFIGURABLE == 0 {
                        throw!(JSException, create_error(data!("SyntaxError"), create_string_from_array("Restricted global property")));
                    }
                }
            }
        }

        // A var/function declaration cannot replace an existing global
        // lexical. The filter is conservative and avoids a scope lookup for
        // names which cannot collide.
        fn fs_validate_global_var(scope: Scope, name: i32) {
            let possible: i64 = fs_global_lexical_filter & fs_property_key_bit(name);
            if possible != (0 as i64) {
                let existing: i32 = variablemap_get(scope, name);
                if existing >= 0 {
                    if fs_scope_flags(scope, existing) & (VARIABLE_LET | VARIABLE_CONST) != 0 {
                        throw!(JSException, create_error(data!("SyntaxError"), create_string_from_array("Duplicate global declaration")));
                    }
                }
            }
            if !ref_test!(global_this, null) {
                if !fs_is_extensible(global_this) && ref_test!(get_own_property(global_this, name), null) {
                    throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot declare global variable")));
                }
            }
        }

        fn fs_validate_global_function(name: i32) {
            if ref_test!(global_this, null) { return; }
            let property: Nullable<Property> = get_own_property(global_this, name);
            if ref_test!(property, null) {
                if !fs_is_extensible(global_this) {
                    throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot declare global function")));
                }
                return;
            }
            let descriptor: Property = property as Property;
            if descriptor.flags & PROPERTY_CONFIGURABLE != 0 { return; }
            if (ref_test!(descriptor.value, null) || !ref_test!(descriptor.value, AccessorMethod))
                && descriptor.flags & PROPERTY_WRITABLE != 0
                && descriptor.flags & PROPERTY_ENUMERABLE != 0 { return; }
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot declare global function")));
        }

        fn fs_predeclare_global_lexical(scope: Scope, name: i32, var_flag: i32) {
            let uninitialized: i31ref = 4 as i31ref;
            // All names were validated before any of them were installed, so
            // avoid repeating global lookup and descriptor checks here.
            variablemap_set(scope, fs_binding_metadata(name, var_flag), uninitialized);
            fs_global_lexical_filter = fs_global_lexical_filter | fs_property_key_bit(name);
        }

        fn fs_script_lexicals_instantiated() {}

        fn fs_predeclare_parameter(scope: Scope, name: i32) {
            let uninitialized: i31ref = 4 as i31ref;
            variablemap_set(scope, fs_binding_metadata(name, VARIABLE_PARAM), uninitialized);
        }

        // A separate body var environment inherits initial values of same-named
        // parameters; other var bindings start undefined.
        fn fs_declare_body_var(scope: Scope, name: i32) {
            let parent: Scope = scope.parent as Scope;
            let slot: i32 = variablemap_get(parent, name);
            let value: anyref = null;
            if slot >= 0 {
                if fs_scope_flags(parent, slot) & VARIABLE_PARAM != 0 {
                    value = fs_scope_read(parent, slot);
                }
            }
            declare_variable(scope, name, value, VARIABLE_VAR);
        }

        fn fs_scope_write(scope: Scope, slot: i32, value: anyref) {
            let entries: EntriesArray = scope.entries;
            if scope == (global_scope as Scope) {
                let flags: i32 = fs_binding_flags(entries[slot * 2]);
                if flags & (VARIABLE_VAR | VARIABLE_FUNC | VARIABLE_GLOBAL_OBJECT) != 0 && !ref_test!(global_this, null) {
                    let name: i32 = fs_binding_key(entries[slot * 2]);
                    if !ref_test!(get_property(global_this, name), null) {
                        set_property_value(global_this, name, value);
                        return;
                    }
                }
            }
            entries[slot * 2 + 1] = value;
        }

        fn declare_variable(scope: Scope, name: i32, value: anyref, var_flag: i32) {
            fs_declare_binding(scope, name, value, var_flag, null);
        }

        fn fs_declare_binding(scope: Scope, name: i32, value: anyref, var_flag: i32, metadata: anyref) {
            let existing: i32 = variablemap_get(scope, name);
            let flags: i32;
            // A source declaration initializes the binding established at
            // script/block/function entry. Script prevalidation separately
            // rejects an uninitialized binding left by an earlier script.
            if existing >= 0 {
                flags = fs_scope_flags(scope, existing);
                if flags == var_flag && flags & (VARIABLE_LET | VARIABLE_CONST | VARIABLE_PARAM) != 0 && fs_scope_uninitialized(scope, existing) {
                    let entries: EntriesArray = scope.entries;
                    entries[existing * 2 + 1] = value;
                    return;
                }
            }
            if scope == (global_scope as Scope) && !ref_test!(global_this, null) && var_flag & (VARIABLE_LET | VARIABLE_CONST) != 0 {
                if existing >= 0 {
                    flags = fs_scope_flags(scope, existing);
                    if flags & VARIABLE_GLOBAL_OBJECT == 0 || flags & VARIABLE_GLOBAL_DECLARED != 0 {
                        throw!(JSException, create_error(data!("SyntaxError"), create_string_from_array("Duplicate global declaration")));
                    }
                }
                let property: Nullable<Property> = get_own_property(global_this, name);
                if !ref_test!(property, null) {
                    if (property as Property).flags & PROPERTY_CONFIGURABLE == 0 {
                        throw!(JSException, create_error(data!("SyntaxError"), create_string_from_array("Restricted global property")));
                    }
                }
                // A global lexical binding is distinct from, and shadows, a
                // configurable object property of the same name.
                variablemap_set(scope, fs_binding_metadata(name, var_flag), value);
                fs_global_lexical_filter = fs_global_lexical_filter | fs_property_key_bit(name);
                return;
            }
            if existing < 0 {
                if scope == (global_scope as Scope) && !ref_test!(global_this, null) && var_flag & (VARIABLE_VAR | VARIABLE_FUNC) != 0 {
                    var_flag = var_flag | VARIABLE_GLOBAL_OBJECT | VARIABLE_GLOBAL_DECLARED;
                    metadata = null;
                }
                if ref_test!(metadata, null) {
                    metadata = fs_binding_metadata(name, var_flag);
                }
                variablemap_set(scope, metadata, value);
                if scope == (global_scope as Scope) && !ref_test!(global_this, null) && var_flag & (VARIABLE_VAR | VARIABLE_FUNC) != 0 {
                    let object: GlobalThis = global_this as GlobalThis;
                    if ref_test!(get_own_property(object, name), null) {
                        propertymap_set(object.properties, name, Property {
                            value: value, flags: PROPERTY_WRITABLE | PROPERTY_ENUMERABLE, key: 0
                        });
                        // The non-configurable global property owns the value;
                        // do not retain a stale second root in the scope table.
                        let entries: EntriesArray = scope.entries;
                        entries[(scope.size - 1) * 2 + 1] = null;
                    } else if var_flag & VARIABLE_FUNC != 0 || !ref_test!(value, null) {
                        // A hoisted var declaration without an initializer
                        // creates a binding but does not write an existing
                        // object property or invoke its setter.
                        set_property_value(object, name, value);
                    }
                }
            } else {
                flags = fs_scope_flags(scope, existing);
                if flags & VARIABLE_PARAM != 0 || flags & VARIABLE_VAR != 0 || flags & VARIABLE_FUNC != 0 {
                    if scope == (global_scope as Scope) && flags & VARIABLE_GLOBAL_OBJECT != 0 && !ref_test!(global_this, null) {
                        let entries: EntriesArray = scope.entries;
                        entries[existing * 2] = fs_binding_metadata(name, flags | VARIABLE_GLOBAL_DECLARED);
                        if ref_test!(get_own_property(global_this, name), null) {
                            propertymap_set((global_this as GlobalThis).properties, name, Property {
                                value: value, flags: PROPERTY_WRITABLE | PROPERTY_ENUMERABLE, key: 0
                            });
                            return;
                        }
                    }
                    // Hoisting emits an undefined-valued var declaration;
                    // any initializer is assigned at its source position.
                    // Re-declaring a binding must not erase its value.
                    if scope == (global_scope as Scope) && var_flag == VARIABLE_VAR && ref_test!(value, null) { return; }
                    fs_scope_write(scope, existing, value);
                } else if flags & VARIABLE_CONST != 0 {
                    // const declaration, throw error
                    throw!(JSException, create_error(data!("SyntaxError"), create_string_from_array("Duplicate lexical declaration")));
                } else if flags & VARIABLE_LET {
                    // let declaration, throw error
                    throw!(JSException, create_error(data!("SyntaxError"), create_string_from_array("Duplicate lexical declaration")));
                }
            }
        }

        fn variablemap_set(map: Scope, metadata: anyref, value: anyref) {
            let entries: EntriesArray = map.entries;
            let size: i32 = map.size;
            // Only new bindings reach this path; declaration already looked up
            // the key. Capacity counts references, with two per binding.
            let capacity: i32 = len!(entries);
            if size * 2 >= capacity {
                let next: i32 = capacity * 2;
                if next == 0 { next = 8; }
                let grown: EntriesArray = [null; next];
                array_copy(EntriesArray, EntriesArray, grown, 0, entries, 0, size * 2);
                map.entries = grown;
                entries = grown;
            }
            entries[size * 2] = metadata;
            entries[size * 2 + 1] = value;
            map.size = size + 1;
        }

        fn variablemap_delete(map: Scope, key: i32) {
            let entries: EntriesArray = map.entries;
            let mut i: i32 = 0;
            let size: i32 = map.size;
            // Used for dynamic global properties; lexical bindings cannot be
            // deleted. Keep active entries dense, including after deleting 0.
            while i < size {
                if fs_binding_key(entries[i * 2]) == key {
                    while i + 1 < size {
                        entries[i * 2] = entries[(i + 1) * 2];
                        entries[i * 2 + 1] = entries[(i + 1) * 2 + 1];
                        i += 1;
                    }
                    entries[(size - 1) * 2] = null;
                    entries[(size - 1) * 2 + 1] = null;
                    map.size = size - 1;
                    return;
                }
                i += 1;
            }
        }

        fn create_reference_error(name: i32) -> anyref {
            return create_error(data!("ReferenceError"), ToString(offset_to_string(name)));
        }

        // This is doing the same thing that get_variable, but if it can't find a variable it just
        // returns undefined, so it doesn't error out for typeof
        fn get_variable_for_typeof(scope: Scope, name: i32) -> anyref {
            let mut current_scope: Nullable<Scope> = scope;
            let slot: i32;

            while 1 {
                slot = variablemap_get(current_scope as Scope, name);
                if slot >= 0 { if !fs_binding_present(current_scope as Scope, slot, name) { slot = -1; } }
                if slot < 0 {
                    current_scope = current_scope.parent;
                    if ref_test!(current_scope, null) {
                        if !ref_test!(global_this, null) {
                            if !ref_test!(get_property(global_this, name), null) { return get_property_value(global_this, name); }
                        }
                        return null;
                    }
                } else {
                    return fs_scope_read(current_scope as Scope, slot);
                }
            }

            return null;
        }

        fn get_variable(scope: Scope, name: i32) -> anyref {
            let mut current_scope: Nullable<Scope> = scope;
            let slot: i32;

            while 1 {
                slot = variablemap_get(current_scope as Scope, name);
                if slot >= 0 { if !fs_binding_present(current_scope as Scope, slot, name) { slot = -1; } }
                if slot < 0 {
                    current_scope = current_scope.parent;
                    if ref_test!(current_scope, null) {
                        if !ref_test!(global_this, null) {
                            if !ref_test!(get_property(global_this, name), null) { return get_property_value(global_this, name); }
                        }
                        throw!(JSException, create_reference_error(name));
                    }
                } else {
                    return fs_scope_read(current_scope as Scope, slot);
                }
            }
            throw!(JSException, 103 as i31ref);
        }

        fn get_propertymap(target: anyref) -> Nullable<PropertyMap> {
            // TODO: as long as objects like Function and String are just another objects
            // we will have to reimplement a lot of stuff like this. It would be great
            // to research parent and child types
             if ref_test!(target, Object) {
                return (target as Object).properties;
            } else if ref_test!(target, ArgumentsObject) {
                return fs_arguments_properties(target as ArgumentsObject);
            } else if ref_test!(target, Function) {
                return fs_function_properties(target as Function);
            } else if ref_test!(target, Promise) {
                return (target as Promise).properties;
            } else if ref_test!(target, Generator) {
                return (target as Generator).properties;
            } else if ref_test!(target, AsyncGenerator) {
                return (target as AsyncGenerator).properties;
            } else if ref_test!(target, GlobalThis) {
                return (target as GlobalThis).properties;
            } else if ref_test!(target, Array) {
                return (target as Array).properties;
            }

            return null;
        }

        fn fs_ensure_propertymap(target: anyref) -> Nullable<PropertyMap> {
            if ref_test!(target, Array) { return fs_array_properties(target as Array); }
            if ref_test!(target, Promise) { return fs_promise_properties(target as Promise); }
            return get_propertymap(target);
        }

        fn fs_existing_private_environment(scope: Nullable<Scope>) -> Nullable<PrivateEnvironment> {
            let mut current: Nullable<Scope> = scope;
            let slot: i32;
            let entries: EntriesArray;
            while !ref_test!(current, null) {
                slot = variablemap_get(current as Scope, fs_private_environment_binding);
                if slot >= 0 {
                    entries = (current as Scope).entries;
                    return entries[slot * 2 + 1] as PrivateEnvironment;
                }
                current = (current as Scope).parent;
            }
            return null;
        }

        fn fs_private_environment_at(scope: Scope, depth: i32) -> PrivateEnvironment {
            let mut environment: Nullable<PrivateEnvironment> = fs_existing_private_environment(scope);
            let mut remaining: i32 = depth;
            while remaining > 0 && !ref_test!(environment, null) {
                environment = (environment as PrivateEnvironment).parent;
                remaining -= 1;
            }
            if ref_test!(environment, null) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid private environment")));
            }
            return environment as PrivateEnvironment;
        }

        fn fs_install_private_environment(scope: Scope, descriptor_count: i32, instance_slot_count: i32, static_slot_count: i32) {
            let environment: PrivateEnvironment = PrivateEnvironment {
                parent: fs_existing_private_environment(scope.parent),
                descriptor_count: descriptor_count,
                instance_slot_count: instance_slot_count,
                static_slot_count: static_slot_count,
                descriptors: [null; descriptor_count],
            };
            let key: i32 = fs_private_environment_binding;
            let existing: i32 = variablemap_get(scope, key);
            if existing >= 0 {
                let entries: EntriesArray = scope.entries;
                entries[existing * 2 + 1] = environment;
            } else {
                variablemap_set(scope, fs_binding_metadata(key, 0), environment);
            }
        }

        fn fs_configure_private_descriptor(environment: PrivateEnvironment, slot: i32, kind: i32, storage_slot: i32) {
            if slot < 0 || slot >= environment.descriptor_count { fs_private_type_error(); }
            let descriptors: PrivateElementDescriptors = environment.descriptors;
            if !ref_test!(descriptors[slot], null) { fs_private_type_error(); }
            descriptors[slot] = PrivateElementDescriptor {
                kind: kind,
                storage_slot: storage_slot,
                method: null,
                getter: null,
                setter: null,
            };
        }

        fn fs_private_descriptor(environment: PrivateEnvironment, slot: i32) -> Nullable<PrivateElementDescriptor> {
            if slot < 0 || slot >= environment.descriptor_count { return null; }
            let descriptors: PrivateElementDescriptors = environment.descriptors;
            return descriptors[slot];
        }

        fn fs_private_kind_is_static(kind: i32) -> i32 {
            return kind == FS_PRIVATE_STATIC_FIELD || kind == FS_PRIVATE_STATIC_METHOD || kind == FS_PRIVATE_STATIC_ACCESSOR;
        }

        fn fs_private_brand(map: PropertyMap, environment: PrivateEnvironment, is_static: i32) -> Nullable<PrivateBrandRecord> {
            if ref_test!(map.interner, null) { return null; }
            let interner: Interner = map.interner as Interner;
            let brands: PrivateBrandArray = interner.private_brands;
            let mut index: i32 = 0;
            while index < len!(brands) {
                if ref_test!(brands[index], null) { return null; }
                let brand: PrivateBrandRecord = brands[index] as PrivateBrandRecord;
                if brand.environment == environment && brand.is_static == is_static { return brand; }
                index += 1;
            }
            return null;
        }

        fn fs_private_type_error() {
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Private field access on an object without the required brand")));
        }

        fn fs_private_brand_record(target: anyref, environment: PrivateEnvironment, is_static: i32) -> PrivateBrandRecord {
            if !is_object(target) { fs_private_type_error(); }
            let maybe_map: Nullable<PropertyMap> = fs_ensure_propertymap(target);
            if ref_test!(maybe_map, null) { fs_private_type_error(); }
            let map: PropertyMap = maybe_map as PropertyMap;
            if ref_test!(map.interner, null) { map.interner = create_interner(); }
            let interner: Interner = map.interner as Interner;
            let brand: Nullable<PrivateBrandRecord> = fs_private_brand(map, environment, is_static);
            if !ref_test!(brand, null) { return brand as PrivateBrandRecord; }
            let mut slot_count: i32 = environment.instance_slot_count;
            if is_static != 0 { slot_count = environment.static_slot_count; }
            let values: PrivateValues = [null; slot_count];
            let states: I32Array = [0; slot_count];
            let created: PrivateBrandRecord = PrivateBrandRecord { environment: environment, is_static: is_static, values: values, states: states };
            let mut brands: PrivateBrandArray = interner.private_brands;
            let capacity: i32 = len!(brands);
            let mut size: i32 = 0;
            while size < capacity {
                if ref_test!(brands[size], null) { break; }
                size += 1;
            }
            if size >= capacity {
                let next: i32 = capacity * 2;
                if next == 0 { next = 2; }
                let grown: PrivateBrandArray = [null; next];
                array_copy(PrivateBrandArray, PrivateBrandArray, grown, 0, brands, 0, size);
                interner.private_brands = grown;
                brands = grown;
            }
            brands[size] = created;
            return created;
        }

        fn fs_brand_private_element(target: anyref, environment: PrivateEnvironment, slot: i32) {
            let maybe_descriptor: Nullable<PrivateElementDescriptor> = fs_private_descriptor(environment, slot);
            if ref_test!(maybe_descriptor, null) { fs_private_type_error(); }
            let kind: i32 = (maybe_descriptor as PrivateElementDescriptor).kind;
            if kind != FS_PRIVATE_INSTANCE_METHOD && kind != FS_PRIVATE_STATIC_METHOD
                && kind != FS_PRIVATE_INSTANCE_ACCESSOR && kind != FS_PRIVATE_STATIC_ACCESSOR {
                fs_private_type_error();
            }
            let descriptor: PrivateElementDescriptor = maybe_descriptor as PrivateElementDescriptor;
            let brand: PrivateBrandRecord = fs_private_brand_record(target, environment, fs_private_kind_is_static(kind));
            let storage_slot: i32 = descriptor.storage_slot;
            let states: I32Array = brand.states;
            // Each constructor application installs each instance private
            // method/accessor brand once. Seeing it again means an object was
            // stamped twice (for example, a derived constructor returned the
            // same object on two invocations), which must throw.
            if states[storage_slot] != 0 { fs_private_type_error(); }
            states[storage_slot] = 2;
        }

        fn fs_define_private_callable(target: anyref, environment: PrivateEnvironment, slot: i32, callable: Function, call_kind: i32, name_offset: i32) {
            let maybe_descriptor: Nullable<PrivateElementDescriptor> = fs_private_descriptor(environment, slot);
            if ref_test!(maybe_descriptor, null) { fs_private_type_error(); }
            let descriptor: PrivateElementDescriptor = maybe_descriptor as PrivateElementDescriptor;
            let mut name: String = add_strings(create_string_from_array("#"), offset_to_string(name_offset) as String);
            if call_kind == 1 { name = add_strings(create_string_from_array("get "), name); }
            else if call_kind == 2 { name = add_strings(create_string_from_array("set "), name); }
            fs_set_function_name(callable, name);
            callable.home_object = target;
            if descriptor.kind == FS_PRIVATE_INSTANCE_METHOD || descriptor.kind == FS_PRIVATE_STATIC_METHOD {
                if call_kind != 0 { fs_private_type_error(); }
                descriptor.method = callable;
            } else if descriptor.kind == FS_PRIVATE_INSTANCE_ACCESSOR || descriptor.kind == FS_PRIVATE_STATIC_ACCESSOR {
                if call_kind == 1 {
                    if !ref_test!(descriptor.getter, null) { fs_private_type_error(); }
                    descriptor.getter = callable;
                }
                else if call_kind == 2 {
                    if !ref_test!(descriptor.setter, null) { fs_private_type_error(); }
                    descriptor.setter = callable;
                }
                else { fs_private_type_error(); }
            } else {
                fs_private_type_error();
            }
            if descriptor.kind == FS_PRIVATE_STATIC_METHOD {
                fs_brand_private_element(target, environment, slot);
            } else if descriptor.kind == FS_PRIVATE_STATIC_ACCESSOR {
                // A getter and setter form one private element. Brand on its
                // first half; permit only the complementary second half.
                let brand: PrivateBrandRecord = fs_private_brand_record(target, environment, 1);
                let states: I32Array = brand.states;
                let storage_slot: i32 = descriptor.storage_slot;
                if states[storage_slot] == 0 {
                    fs_brand_private_element(target, environment, slot);
                } else if states[storage_slot] != 2
                    || ref_test!(descriptor.getter, null)
                    || ref_test!(descriptor.setter, null) {
                    fs_private_type_error();
                }
            }
        }

        fn fs_define_private_field(target: anyref, environment: PrivateEnvironment, slot: i32, value: anyref) {
            let maybe_descriptor: Nullable<PrivateElementDescriptor> = fs_private_descriptor(environment, slot);
            if ref_test!(maybe_descriptor, null) { fs_private_type_error(); }
            let kind: i32 = (maybe_descriptor as PrivateElementDescriptor).kind;
            if kind != FS_PRIVATE_INSTANCE_FIELD && kind != FS_PRIVATE_STATIC_FIELD { fs_private_type_error(); }
            let brand: PrivateBrandRecord = fs_private_brand_record(target, environment, fs_private_kind_is_static(kind));
            let storage_slot: i32 = (maybe_descriptor as PrivateElementDescriptor).storage_slot;
            let values: PrivateValues = brand.values;
            let states: I32Array = brand.states;
            if states[storage_slot] != 0 { fs_private_type_error(); }
            values[storage_slot] = value;
            states[storage_slot] = 1;
        }

        fn fs_get_private_field(target: anyref, environment: PrivateEnvironment, slot: i32) -> anyref {
            let maybe_descriptor: Nullable<PrivateElementDescriptor> = fs_private_descriptor(environment, slot);
            if ref_test!(maybe_descriptor, null) { fs_private_type_error(); }
            let descriptor: PrivateElementDescriptor = maybe_descriptor as PrivateElementDescriptor;
            let maybe_map: Nullable<PropertyMap> = fs_existing_propertymap(target);
            if ref_test!(maybe_map, null) { fs_private_type_error(); }
            let brand: Nullable<PrivateBrandRecord> = fs_private_brand(maybe_map as PropertyMap, environment, fs_private_kind_is_static(descriptor.kind));
            if ref_test!(brand, null) { fs_private_type_error(); }
            let record: PrivateBrandRecord = brand as PrivateBrandRecord;
            let storage_slot: i32 = descriptor.storage_slot;
            let values: PrivateValues = record.values;
            let states: I32Array = record.states;
            if states[storage_slot] == 0 { fs_private_type_error(); }
            if descriptor.kind == FS_PRIVATE_INSTANCE_FIELD || descriptor.kind == FS_PRIVATE_STATIC_FIELD {
                if states[storage_slot] != 1 { fs_private_type_error(); }
                return values[storage_slot];
            }
            if descriptor.kind == FS_PRIVATE_INSTANCE_METHOD || descriptor.kind == FS_PRIVATE_STATIC_METHOD {
                if states[storage_slot] == 2 && ref_test!(descriptor.method, Function) {
                    return descriptor.method;
                }
                fs_private_type_error();
            }
            if descriptor.kind == FS_PRIVATE_INSTANCE_ACCESSOR || descriptor.kind == FS_PRIVATE_STATIC_ACCESSOR {
                if states[storage_slot] == 2 && ref_test!(descriptor.getter, Function) {
                    return call_function(descriptor.getter, target, create_arguments_0(), null);
                }
                fs_private_type_error();
            }
            fs_private_type_error();
            return null;
        }

        fn fs_private_field_in(target: anyref, environment: PrivateEnvironment, slot: i32) -> i32 {
            if !is_object(target) { fs_private_type_error(); }
            let maybe_map: Nullable<PropertyMap> = fs_existing_propertymap(target);
            if ref_test!(maybe_map, null) { return 0; }
            let maybe_descriptor: Nullable<PrivateElementDescriptor> = fs_private_descriptor(environment, slot);
            if ref_test!(maybe_descriptor, null) { fs_private_type_error(); }
            let descriptor: PrivateElementDescriptor = maybe_descriptor as PrivateElementDescriptor;
            let brand: Nullable<PrivateBrandRecord> = fs_private_brand(maybe_map as PropertyMap, environment, fs_private_kind_is_static(descriptor.kind));
            if ref_test!(brand, null) { return 0; }
            let record: PrivateBrandRecord = brand as PrivateBrandRecord;
            let states: I32Array = record.states;
            let storage_slot: i32 = descriptor.storage_slot;
            return states[storage_slot] != 0;
        }

        fn fs_set_private_field(target: anyref, environment: PrivateEnvironment, slot: i32, value: anyref) -> anyref {
            let maybe_descriptor: Nullable<PrivateElementDescriptor> = fs_private_descriptor(environment, slot);
            if ref_test!(maybe_descriptor, null) { fs_private_type_error(); }
            let descriptor: PrivateElementDescriptor = maybe_descriptor as PrivateElementDescriptor;
            let maybe_map: Nullable<PropertyMap> = fs_existing_propertymap(target);
            if ref_test!(maybe_map, null) { fs_private_type_error(); }
            let brand: Nullable<PrivateBrandRecord> = fs_private_brand(maybe_map as PropertyMap, environment, fs_private_kind_is_static(descriptor.kind));
            if ref_test!(brand, null) { fs_private_type_error(); }
            let record: PrivateBrandRecord = brand as PrivateBrandRecord;
            let storage_slot: i32 = descriptor.storage_slot;
            let values: PrivateValues = record.values;
            let states: I32Array = record.states;
            if states[storage_slot] == 0 { fs_private_type_error(); }
            if descriptor.kind == FS_PRIVATE_INSTANCE_FIELD || descriptor.kind == FS_PRIVATE_STATIC_FIELD {
                if states[storage_slot] != 1 { fs_private_type_error(); }
                values[storage_slot] = value;
                return value;
            }
            if descriptor.kind == FS_PRIVATE_INSTANCE_ACCESSOR || descriptor.kind == FS_PRIVATE_STATIC_ACCESSOR {
                if states[storage_slot] == 2 && ref_test!(descriptor.setter, Function) {
                    call_function(descriptor.setter, target, create_arguments_1(value), null);
                    return value;
                }
            }
            fs_private_type_error();
            return value;
        }

        fn get_enumerable_property_names(target: anyref) -> StringArray {
            // The common case has no enumerable properties anywhere above the
            // receiver. Avoid a per-key shadow set for dense arrays and plain
            // objects in that case.
            if !fs_has_enumerable_prototype(target) {
                return get_own_enumerable_property_names(target);
            }
            let seen: ForInSeen = fs_for_in_seen_new();
            return fs_for_in_property_names(target, seen);
        }

        fn fs_has_enumerable_prototype(target: anyref) -> i32 {
            let parent: anyref = get_own_prototype(target);
            while !ref_test!(parent, null) {
                let parent_names: StringArray = get_own_enumerable_property_names(parent);
                if len!(parent_names) != 0 { return 1; }
                parent = get_own_prototype(parent);
            }
            return 0;
        }

        fn get_own_enumerable_property_names(target: anyref) -> StringArray {
            return get_property_names(target, 1, PROPERTY_ENUMERABLE);
        }

        fn get_own_property_names(target: anyref) -> StringArray {
            return get_property_names(target, 1, 0);
        }

        fn get_property_names(target: anyref, own: i32, flags: i32) -> StringArray {
            if ref_test!(target, Array) {
                return fs_array_property_names(target as Array, own, flags);
            }
            if ref_test!(target, Object) {
                let inner: anyref = (target as Object).value;
                if !ref_test!(inner, null) && (ref_test!(inner, String) || ref_test!(inner, StaticString)) {
                    let remainder: StringArray = fs_ordinary_property_names(target, own, flags);
                    let count: i32 = fs_regex_string_length(inner);
                    let extra: i32 = 0;
                    if flags == 0 { extra = 1; }
                    if (count as i64) + (extra as i64) + (len!(remainder) as i64) > (2147483647 as i64) {
                        throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Too many property keys")));
                    }
                    let names: StringArray = [null; count + extra + len!(remainder)];
                    let i: i32 = 0;
                    while i < count { names[i] = ToString(new_number(i as f64)); i += 1; }
                    if extra != 0 { names[count] = offset_to_string(data!("length")); }
                    let j: i32 = 0;
                    while j < len!(remainder) { names[count + extra + j] = remainder[j]; j += 1; }
                    return names;
                }
            }
            if fs_is_uint8array(target) {
                let remainder: StringArray = fs_ordinary_property_names(target, own, flags);
                let count: i32 = fs_uint8array_length(fs_uint8array_record(target));
                if count < 0 { count = 0; }
                let rest_count: i32 = len!(remainder);
                if (count as i64) + (rest_count as i64) > (2147483647 as i64) {
                    throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Too many property keys")));
                }
                let names: StringArray = [null; count + rest_count];
                let i: i32 = 0;
                while i < count { names[i] = ToString(new_number(i as f64)); i += 1; }
                let j: i32 = 0;
                while j < rest_count { names[count + j] = remainder[j]; j += 1; }
                return names;
            }
            return fs_ordinary_property_names(target, own, flags);
        }

        // for-in visits each string key once across the prototype chain. A
        // non-enumerable own property still shadows an enumerable inherited
        // property, so record every own name before deciding whether to emit
        // it. The transient map lives only for this enumeration.
        fn fs_for_in_property_names(target: anyref, seen: ForInSeen) -> StringArray {
            if ref_test!(target, null) { return []; }
            let all: StringArray = get_property_names(target, 1, 0);
            let own: StringArray = [null; len!(all)];
            let own_count: i32 = 0;
            let i: i32 = 0;
            while i < len!(all) {
                let key: String = all[i] as String;
                if !fs_for_in_seen_add(seen, key) {
                    if fs_is_own_enumerable_string(target, key) {
                        own[own_count] = key;
                        own_count += 1;
                    }
                }
                i += 1;
            }
            let parent: anyref = get_own_prototype(target);
            let inherited: StringArray = [];
            if !ref_test!(parent, null) {
                inherited = fs_for_in_property_names(parent, seen);
            }
            let total: i64 = (own_count as i64) + (len!(inherited) as i64);
            if total > (2147483647 as i64) {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Too many property keys")));
            }
            let names: StringArray = [null; total as i32];
            i = 0;
            while i < own_count { names[i] = own[i]; i += 1; }
            let j: i32 = 0;
            while j < len!(inherited) { names[i] = inherited[j]; i += 1; j += 1; }
            return names;
        }

        fn fs_is_own_enumerable_string(target: anyref, key: String) -> i32 {
            // Dense slots are always enumerable, even after freeze/seal. Check
            // them before descriptor lookup: frozen dense slots synthesize a
            // Property on reflective lookup, which would allocate once per
            // key when for-in traverses an enumerable prototype chain.
            if ref_test!(target, Array) {
                let array: Array = target as Array;
                let index: i64 = fs_array_index_key(key);
                if index >= (0 as i64) && index < (array.length as i64) {
                    if is_array_element_available(array, index as i32) { return 1; }
                }
            }
            let property: Nullable<Property> = get_own_property_str(target, key);
            if !ref_test!(property, null) {
                return (property as Property).flags & PROPERTY_ENUMERABLE != 0;
            }
            if ref_test!(target, Array) {
                let index: i64 = fs_array_index_key(key);
                if index >= (0 as i64) && index < ((target as Array).length as i64) {
                    return is_array_element_available(target as Array, index as i32);
                }
                return 0;
            }
            if fs_is_uint8array(target) {
                let view: Uint8ArrayRecord = fs_uint8array_record(target);
                let index: i64 = fs_uint8array_index_key(key);
                return fs_uint8array_valid_index(view, index);
            }
            if ref_test!(target, Object) {
                let inner: anyref = (target as Object).value;
                if ref_test!(inner, String) || ref_test!(inner, StaticString) {
                    let index: i64 = fs_array_index_key(key);
                    return index >= (0 as i64) && index < (fs_regex_string_length(inner) as i64);
                }
            }
            return 0;
        }

        fn fs_for_in_seen_new() -> ForInSeen {
            return ForInSeen { keys: [null; 16], size: 0 };
        }

        fn fs_for_in_seen_add(seen: ForInSeen, key: String) -> i32 {
            let keys: StringArray = seen.keys;
            if ((seen.size as i64) + 1) * 2 > (len!(keys) as i64) {
                if len!(keys) >= (1073741824 as i32) {
                    throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Too many property keys")));
                }
                let grown: StringArray = [null; len!(keys) * 2];
                let i: i32 = 0;
                while i < len!(keys) {
                    if !ref_test!(keys[i], null) {
                        let slot: i32 = fs_for_in_seen_insert(grown, keys[i] as String);
                        grown[slot] = keys[i];
                    }
                    i += 1;
                }
                seen.keys = grown;
                keys = grown;
            }
            let at: i32 = fs_for_in_seen_insert(keys, key);
            if ref_test!(keys[at], null) {
                keys[at] = key;
                seen.size = seen.size + 1;
                return 0;
            }
            return 1;
        }

        fn fs_for_in_seen_insert(keys: StringArray, key: String) -> i32 {
            let hash: i32 = -2128831035;
            let data: I32Array = key.data;
            let i: i32 = 0;
            while i < key.length {
                hash = (hash ^ data[i]) * 16777619;
                i += 1;
            }
            let at: i32 = hash & (len!(keys) - 1);
            while !ref_test!(keys[at], null) {
                if are_strings_eq(keys[at] as String, key) { return at; }
                at = (at + 1) & (len!(keys) - 1);
            }
            return at;
        }

        // Ordinary Array elements live in dense backing storage, separate from
        // the named-property map. Reflect them here, where every reflected key
        // necessarily needs a String, while keeping the Array representation
        // compact until enumeration is requested. Exceptional indexed
        // descriptors punch a hole in dense storage and remain in the map; we
        // merge those indices into the ascending integer-key prefix.
        fn fs_array_property_names(array: Array, own: i32, flags: i32) -> StringArray {
            let ordinary: StringArray = fs_empty_string_array;
            if !ref_test!(array.properties, null) {
                ordinary = fs_ordinary_property_names(array, 1, flags);
            }
            let indexed_count: i32 = 0;
            let ordinary_count: i32 = 0;
            let i: i32 = 0;
            while i < len!(ordinary) {
                let key: String = ordinary[i] as String;
                let property_index: i64 = fs_array_index_key(key);
                if property_index >= (0 as i64) { indexed_count += 1; }
                else { ordinary_count += 1; }
                i += 1;
            }
            let index_values: Nullable<I64Array> = null;
            if indexed_count > 0 {
                index_values = [0; indexed_count];
                let indices: I64Array = index_values as I64Array;
                let index_at: i32 = 0;
                i = 0;
                while i < len!(ordinary) {
                    let key: String = ordinary[i] as String;
                    let property_index: i64 = fs_array_index_key(key);
                    if property_index >= (0 as i64) {
                        indices[index_at] = property_index;
                        index_at += 1;
                    }
                    i += 1;
                }
                fs_sort_array_indices(indices, indexed_count);
            }

            let values: AnyrefArray = array.array;
            let dense_length: i32 = array.length;
            let result_count: i64 = 0;
            let indexed_at: i32 = 0;
            let index: i32 = 0;
            while index < dense_length {
                let present: i32 = !is_empty(values[index]);
                let exceptional: i32 = 0;
                if indexed_at < indexed_count {
                    let indices: I64Array = index_values as I64Array;
                    if indices[indexed_at] == (index as i64) { exceptional = 1; }
                }
                if present || exceptional { result_count += 1; }
                if exceptional { indexed_at += 1; }
                index += 1;
            }
            result_count += (indexed_count - indexed_at) as i64;
            if flags == 0 { result_count += 1; } // own non-enumerable "length"
            result_count += ordinary_count as i64;

            let proto_names: StringArray = [];
            if !own {
                if !ref_test!(array.own_prototype, null) {
                    proto_names = get_enumerable_property_names(array.own_prototype);
                }
            }
            let output_count: i64 = result_count + (len!(proto_names) as i64);
            if output_count > (2147483647 as i64) {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Too many property keys")));
            }
            let names: StringArray = [null; output_count as i32];
            let out: i32 = 0;
            indexed_at = 0;
            index = 0;
            while index < dense_length {
                let present: i32 = !is_empty(values[index]);
                let exceptional: i32 = 0;
                if indexed_at < indexed_count {
                    let indices: I64Array = index_values as I64Array;
                    if indices[indexed_at] == (index as i64) { exceptional = 1; }
                }
                if present || exceptional {
                    names[out] = fs_array_index_to_string(index as i64);
                    out += 1;
                }
                if exceptional { indexed_at += 1; }
                index += 1;
            }
            while indexed_at < indexed_count {
                let indices: I64Array = index_values as I64Array;
                names[out] = fs_array_index_to_string(indices[indexed_at]);
                out += 1;
                indexed_at += 1;
            }
            if flags == 0 {
                names[out] = offset_to_string(data!("length"));
                out += 1;
            }
            i = 0;
            while i < len!(ordinary) {
                let key: String = ordinary[i] as String;
                if fs_array_index_key(key) < (0 as i64) {
                    names[out] = key;
                    out += 1;
                }
                i += 1;
            }
            i = 0;
            while i < len!(proto_names) {
                names[out] = proto_names[i];
                out += 1;
                i += 1;
            }
            return names;
        }

        fn fs_sort_array_indices(values: I64Array, count: i32) {
            // In-place heap sort avoids quadratic insertion shifts when an
            // array has many exceptional indexed descriptors.
            let start: i32 = count / 2;
            while start > 0 {
                start -= 1;
                fs_sift_array_indices(values, start, count);
            }
            let end: i32 = count;
            while end > 1 {
                end -= 1;
                let first: i64 = values[0];
                values[0] = values[end];
                values[end] = first;
                fs_sift_array_indices(values, 0, end);
            }
        }

        fn fs_sift_array_indices(values: I64Array, start: i32, count: i32) {
            let root: i32 = start;
            while root < count / 2 {
                let child: i32 = root * 2 + 1;
                if child + 1 < count {
                    if values[child] < values[child + 1] { child += 1; }
                }
                if values[root] >= values[child] { return; }
                let value: i64 = values[root];
                values[root] = values[child];
                values[child] = value;
                root = child;
            }
        }

        fn fs_array_index_to_string(index: i64) -> String {
            // Array indices are nonnegative integers. Write at most ten
            // decimal digits directly into the final String backing array,
            // avoiding Number objects and number_to_string_memory's scratch
            // digit array.
            let remaining: i64 = index;
            let length: i32 = 1;
            while remaining >= (10 as i64) {
                remaining = remaining / (10 as i64);
                length += 1;
            }
            let data: I32Array = [0; length];
            let value: i64 = index;
            let at: i32 = length;
            while at > 0 {
                at -= 1;
                data[at] = ((value % (10 as i64)) as i32) + 48;
                value = value / (10 as i64);
            }
            return String { data: data, length: length };
        }

        fn fs_ordinary_property_names(target: anyref, own: i32, flags: i32) -> StringArray {
            let mut maybe_propertymap: Nullable<PropertyMap> = get_propertymap(target);
            if ref_test!(maybe_propertymap, null) {
                if own == 0 {
                    let parent: anyref = get_own_prototype(target);
                    if !ref_test!(parent, null) { return get_enumerable_property_names(parent); }
                }
                return [];
            }

            let propertymap: PropertyMap = maybe_propertymap as PropertyMap;
            if !ref_test!(propertymap.shape, null) {
                return fs_compact_property_names(target, propertymap, own, flags);
            }
            let mut i: i32 = 0;
            let mut j: i32 = 0;
            let entries: PropertyEntriesArray = propertymap.entries;
            let mut length: i32 = len!(entries);
            let mut entries_count: i32 = 0;
            let mut property: Property;
            let mut count: i32 = 0;
            let mut maybe_propertymap_entry: Nullable<Property>;
            let mut propertymap_entry: Property;

            // TODO: I don't like it that we need to loop through properties twice. On the other
            // hand if we wanted to loop only once, we might need to resize the array when getting
            // more properties. For now I'm leaving it as is, but might be a good candidate for
            // benchmarking and optimizing
            while i < length {
                maybe_propertymap_entry = entries[i];

                if !ref_test!(maybe_propertymap_entry, null) {
                    property = maybe_propertymap_entry as Property;
                    if flags == 0 || property.flags & flags != 0 {
                        count += 1;
                    }
                }
                i += 1;
            }

            let own_prototype: anyref = get_own_prototype(target);
            let mut proto_names: StringArray = [null; 0];
            if !own {
                if ref_test!(own_prototype, null) {
                    proto_names = [null; 0];
                } else {
                    proto_names = get_enumerable_property_names(own_prototype);
                    count += len!(proto_names);
                }
            }

            let names: StringArray = [null; count];

            i = 0;
            while i < length {
                maybe_propertymap_entry = entries[i];

                if !ref_test!(maybe_propertymap_entry, null) {
                    propertymap_entry = maybe_propertymap_entry as Property;
                    property = propertymap_entry;
                    if flags == 0 || property.flags & flags != 0 {
                        names[j] = get_property_name(propertymap, propertymap_entry.key);

                        j += 1;
                    }
                }
                i += 1;
            }

            i = 0;
            length = len!(proto_names);
            while i < length {
                names[j] = proto_names[i];
                i += 1;
                j += 1;
            }

            return fs_order_ordinary_property_names(target, names, count - len!(proto_names));
        }

        // Ordinary own string keys put canonical array indices first in
        // ascending numeric order. Keep the insertion-ordered fast path free
        // of scratch arrays; only allocate sorting storage when an index key
        // is actually present. `count` excludes inherited names.
        fn fs_order_ordinary_property_names(target: anyref, names: StringArray, count: i32) -> StringArray {
            // Arrays merge their dense elements with exceptional indexed
            // descriptors in fs_array_property_names, which sorts that
            // combined prefix itself.
            if ref_test!(target, Array) { return names; }
            let index_count: i32 = 0;
            let i: i32 = 0;
            let seen_non_index: i32 = 0;
            let previous_index: i64 = -1 as i64;
            let needs_reorder: i32 = 0;
            while i < count {
                let index: i64 = fs_array_index_key(names[i] as String);
                if index >= (0 as i64) {
                    index_count += 1;
                    if seen_non_index || index < previous_index { needs_reorder = 1; }
                    previous_index = index;
                } else {
                    seen_non_index = 1;
                }
                i += 1;
            }
            // The usual insertion order for ordinary names needs no extra
            // memory. An already sorted integer prefix also needs no rewrite.
            if index_count == 0 || !needs_reorder { return names; }

            let indices: I64Array = [0; index_count];
            let at: i32 = 0;
            i = 0;
            while i < count {
                let index: i64 = fs_array_index_key(names[i] as String);
                if index >= (0 as i64) {
                    // Pack the original slot into low bits. Sorting this
                    // composite key keeps integer keys ascending while making
                    // lookup of the corresponding String constant time.
                    indices[at] = (index << 31) | (i as i64);
                    at += 1;
                }
                i += 1;
            }
            fs_sort_array_indices(indices, index_count);

            let ordered: StringArray = [null; len!(names)];
            let out: i32 = 0;
            let sorted: i32 = 0;
            while sorted < index_count {
                ordered[out] = names[(indices[sorted] & 2147483647) as i32];
                out += 1;
                sorted += 1;
            }
            i = 0;
            while i < count {
                let key: String = names[i] as String;
                if fs_array_index_key(key) < (0 as i64) { ordered[out] = key; out += 1; }
                i += 1;
            }
            while i < len!(names) { ordered[out] = names[i]; out += 1; i += 1; }
            return ordered;
        }

        fn get_property_name(propertymap: PropertyMap, key: i32) -> Nullable<String> {
            if key < 0 {
                return get_interned_string_by_key(propertymap.interner, key);
            }

            return offset_to_string(key);
        }

        fn get_enumerable_values(target: anyref) -> AnyrefArray {
            let mut maybe_propertymap: Nullable<PropertyMap> = get_propertymap(target);
            if ref_test!(maybe_propertymap, null) {
                let parent: anyref = get_own_prototype(target);
                if !ref_test!(parent, null) { return get_enumerable_values(parent); }
                return [];
            }

            let propertymap: PropertyMap = maybe_propertymap as PropertyMap;
            if !ref_test!(propertymap.shape, null) {
                return fs_compact_enumerable_values(target, propertymap);
            }
            let mut i: i32 = 0;
            let mut j: i32 = 0;
            let entries: PropertyEntriesArray = propertymap.entries;
            let mut length: i32 = len!(entries);
            let mut entries_count: i32 = 0;
            let mut property: Property;
            let mut count: i32 = 0;

            // TODO: I don't like it that we need to loop through properties twice. On the other
            // hand if we wanted to loop only once, we might need to resize the array when getting
            // more properties. For now I'm leaving it as is, but might be a good candidate for
            // benchmarking and optimizing
            while i < length {
                let maybe_propertymap_entry: Nullable<Property> = entries[i];

                if !ref_test!(maybe_propertymap_entry, null) {
                    property = maybe_propertymap_entry as Property;
                    if property.flags & PROPERTY_ENUMERABLE != 0 {
                        count += 1;
                    }
                }
                i += 1;
            }

            let own_prototype: anyref = get_own_prototype(target);
            let mut proto_values: AnyrefArray = [null; 0];
            if ref_test!(own_prototype, null) {
                proto_values = [null; 0];
            } else {
                proto_values = get_enumerable_values(own_prototype);
                count += len!(proto_values);
            }

            let values: AnyrefArray = [null; count];

            i = 0;
            while i < length {
                let maybe_propertymap_entry: Nullable<Property> = entries[i];

                if !ref_test!(maybe_propertymap_entry, null) {
                    property = maybe_propertymap_entry as Property;
                    if property.flags & PROPERTY_ENUMERABLE != 0 {
                        values[j] = property.value;
                        j += 1;
                    }
                }
                i += 1;
            }

            i = 0;
            length = len!(proto_values);
            while i < length {
                values[j] = proto_values[i];
                i += 1;
                j += 1;
            }

            return values;
        }

        fn get_property_str(target: anyref, name: anyref) -> Nullable<Property> {
            let offset: i32;

            let name_str: String = ToString(name);
            let offset: i32 = get_data_offset_str(name_str.data);

            if offset == 0 {
                current_string_lookup = name_str;
            }

            return get_property(target, offset);
        }

        fn get_property_sym(target: anyref, key: Symbol) -> Nullable<Property> {
            // TODO: this is very similar to get_property, might be good to refactor
            let mut result: Nullable<Property> = null;
            let function: Function;
            let property: Property;
            let global_this: GlobalThis;

            let properties: Nullable<PropertyMap> = get_propertymap(target);
            let own_prototype: anyref = get_own_prototype(target);
            if !ref_test!(properties, null) {
                result = propertymap_get_sym(properties as PropertyMap, key);
                if ref_test!(result, null) {
                    if !ref_test!(own_prototype, null) {
                        result = get_property_sym(own_prototype, key);
                    }
                }
            } else {
                if !ref_test!(own_prototype, null) {
                    result = get_property_sym(own_prototype, key);
                }
            }

            if ref_test!(result, null) {
                return null as Nullable<Property>;
            }

            return result;
        }

        fn get_own_property_sym(target: anyref, key: Symbol) -> Nullable<Property> {
            let mut result: Nullable<Property> = null;
            let property: Property;

            let properties: Nullable<PropertyMap> = get_propertymap(target);
            if !ref_test!(properties, null) {
                result = propertymap_get_sym(properties as PropertyMap, key);
            }

            if ref_test!(result, null) {
                return null as Nullable<Property>;
            }

            return result;
        }

        fn get_own_property_str(target: anyref, name: anyref) -> Nullable<Property> {
            let offset: i32;

            if ref_test!(name, String) {
                offset = get_data_offset_str((name as String).data);
                if offset == 0 { current_string_lookup = name as String; }
            } else if ref_test!(name, StaticString) {
                offset = get_data_offset_static_str(name as StaticString);
                if offset == 0 {
                    current_string_lookup = convert_static_string_to_string(name as StaticString);
                }
            } else {
                // should we try to convert to string again?
                // TODO: implement
                return null as Nullable<Property>;
            }

            return get_own_property(target, offset);
        }

        fn delete_property_str(target: anyref, name: anyref) {
            let offset: i32;

            if ref_test!(name, String) {
                offset = get_data_offset_str((name as String).data);
            } else if ref_test!(name, StaticString) {
                offset = get_data_offset_static_str(name as StaticString);
            } else {
                // should we try to convert to string again?
                // TODO: implement
                return;
            }

            if offset != 0 {
                delete_property(target, offset);
            }
        }

        // Frontend literal reads can take the common own-data path without
        // entering the prototype walker and generic descriptor extractor.
        // This is an index hint only: validate the live entry and its flags.
        fn fs_read_named_property(target: anyref, name: i32) -> anyref {
            if is_null_or_undefined(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot read property of null or undefined")));
            }
            if fs_lookup_cache_enabled && name != 0 && ref_test!(target, Object) {
                let object: Object = target as Object;
                let map: PropertyMap = object.properties;
                if !ref_test!(map.shape, null) { return fs_get_compact_property_value(target, name); }
                let cache_slot: i32 = (name ^ (name >> 9)) & 511;
                let slot: i32 = memory::<i32>[fs_property_slots_offset + cache_slot * 4];
                if slot < map.size {
                    let entries: PropertyEntriesArray = map.entries;
                    let property: Property = entries[slot] as Property;
                    if property.key == name {
                        if (property.flags & (PROPERTY_IS_GETTER | PROPERTY_IS_SETTER)) == 0 {
                            return property.value;
                        }
                    }
                }
            }
            return get_property_value(target, name);
        }

        fn get_property_value(target: anyref, offset: i32) -> anyref {
            // Primitive strings have an own immutable length. Avoid creating a
            // descriptor on ordinary reads and do not consult the prototype.
            if offset == data!("length") && (ref_test!(target, String) || ref_test!(target, StaticString)) {
                return fs_primitive_string_length(target);
            }
            if ref_test!(target, Object) {
                if !ref_test!((target as Object).properties.shape, null) {
                    return fs_get_compact_property_value(target, offset);
                }
            }
            if ref_test!(target, ArgumentsObject) && offset == data!("length") {
                let args: ArgumentsObject = target as ArgumentsObject;
                if ref_test!(args.properties, null) {
                    let values: JSArgs = args.values as JSArgs;
                    return new_number(len!(values) as f64);
                }
            }
            // Reading intrinsic array length does not need a temporary descriptor.
            // Descriptor/reflection APIs still use get_own_property unchanged.
            if ref_test!(target, Array) && offset == data!("length") {
                return new_number((target as Array).length as f64);
            }
            let property: Nullable<Property> = get_property(target, offset);

            if !ref_test!(property, null) {
                return get_value_of_property(property, target);
            }

            return null;
        }

        // `super[key]` looks up on the home object's prototype but invokes an
        // accessor with the current method receiver. Keep that receiver
        // separate from the lookup base, including for symbol keys.
        fn fs_get_property_with_receiver(target: anyref, key: anyref, receiver: anyref) -> anyref {
            if is_null_or_undefined(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot read super property from null prototype")));
            }
            if ref_test!(key, Symbol) {
                let mut current: anyref = target;
                while !ref_test!(current, null) {
                    let property: Nullable<Property> = get_own_property_sym(current, key as Symbol);
                    if !ref_test!(property, null) { return get_value_of_property(property, receiver); }
                    current = get_super_lookup_prototype(current);
                }
                return null;
            }

            let name: String = key as String;
            let offset: i32 = get_data_offset_str(name.data);
            if offset == 0 { current_string_lookup = name; }
            // Dense array elements do not have Property records. Walk the
            // prototype chain explicitly so accessors on later prototypes
            // still receive the original super receiver.
            let index: i64 = fs_array_index_key(name);
            let mut current: anyref = target;
            while !ref_test!(current, null) {
                let property: Nullable<Property> = get_own_property(current, offset);
                if !ref_test!(property, null) { return get_value_of_property(property, receiver); }
                if index >= (0 as i64) && index < (2147483647 as i64) && ref_test!(current, Array) {
                    let array: Array = current as Array;
                    if is_array_element_available(array, index as i32) {
                        let values: AnyrefArray = array.array;
                        return values[index as i32];
                    }
                }
                current = get_super_lookup_prototype(current);
            }
            return null;
        }

        fn get_super_lookup_prototype(value: anyref) -> anyref {
            if ref_test!(value, Array) { return (value as Array).own_prototype; }
            return get_own_prototype(value);
        }

        fn fs_get_named_property_with_receiver(target: anyref, offset: i32, receiver: anyref) -> anyref {
            if is_null_or_undefined(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot read super property from null prototype")));
            }
            let property: Nullable<Property> = get_property(target, offset);
            if !ref_test!(property, null) {
                return get_value_of_property(property, receiver);
            }
            return null;
        }

        fn fs_set_super_property(target: anyref, key: anyref, receiver: anyref, value: anyref) {
            if is_null_or_undefined(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot set super property with null prototype")));
            }
            if !fs_reflect_set(target, key, value, receiver) {
                fs_assignment_rejected();
            }
        }

        fn fs_set_named_super_property(target: anyref, name: i32, receiver: anyref, value: anyref) {
            if is_null_or_undefined(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot set super property with null prototype")));
            }
            if !fs_reflect_set_named(target, name, value, receiver) {
                fs_assignment_rejected();
            }
        }

        fn fs_reflect_set_named(target: anyref, name: i32, value: anyref, receiver: anyref) -> i32 {
            let mut current: anyref = target;
            let mut descriptor: Nullable<Property> = null;
            while !ref_test!(current, null) {
                descriptor = get_own_property(current, name);
                if !ref_test!(descriptor, null) { break; }
                current = get_own_prototype(current);
            }
            if !ref_test!(descriptor, null) {
                let property: Property = descriptor as Property;
                if ref_test!(property.value, AccessorMethod) {
                    let setter: Nullable<Function> = (property.value as AccessorMethod).set;
                    if ref_test!(setter, null) { return 0; }
                    call_function(setter as Function, receiver, create_arguments_1(value), null);
                    return 1;
                }
                if property.flags & PROPERTY_WRITABLE == 0 { return 0; }
            }

            if !is_object(receiver) { return 0; }
            let own: Nullable<Property> = get_own_property(receiver, name);
            if !ref_test!(own, null) {
                let property: Property = own as Property;
                if ref_test!(property.value, AccessorMethod) || property.flags & PROPERTY_WRITABLE == 0 {
                    return 0;
                }
                set_property_value(receiver, name, value);
                return 1;
            }
            if !fs_is_extensible(receiver) { return 0; }
            set_property(receiver, name, create_property(value));
            return 1;
        }

        fn get_property_value_str(target: anyref, name: String) -> anyref {
            let offset: i32 = get_data_offset_str(name.data);
            if offset == 0 { current_string_lookup = name; }
            return get_property_value(target, offset);
        }

        fn get_property_value_sym(target: anyref, key: Symbol) -> anyref {
            let property: Nullable<Property> = get_property_sym(target, key);

            if !ref_test!(property, null) {
                return get_value_of_property(property, target);
            }

            return null;
        }

        // Compiler-generated using scopes use the same linked resource records
        // as DisposableStack without exposing their stack object to JavaScript.
        fn fs_create_disposable_resources() -> DisposableStackRecord {
            // These stacks are never exposed to JavaScript, so avoid wrapping
            // the record in a separate Object for every using scope/iteration.
            return DisposableStackRecord { disposed: 0, resources: null };
        }

        fn fs_unsupported_resource_management() {
            throw!(JSException, create_error(data!("SyntaxError"), create_string_from_array("Unsupported resource declaration scope")));
        }

        fn fs_add_disposable_resource(resources: anyref, value: anyref) {
            if is_null_or_undefined(value) { return; }
            if !is_object(value) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Disposable resources must be objects")));
            }

            let method: anyref = get_property_value_sym(value, symbol_dispose as Symbol);
            if is_null_or_undefined(method) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Resource is not disposable")));
            }
            if !ref_test!(method, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Symbol.dispose is not callable")));
            }

            let state: DisposableStackRecord = fs_disposable_stack_record(resources);
            fs_disposable_stack_push(state, method as Function, value, 0);
        }

        fn fs_declare_using(scope: Scope, name: i32, resources: anyref, value: anyref) {
            fs_add_disposable_resource(resources, value);
            declare_variable(scope, name, value, VARIABLE_CONST);
        }

        fn fs_dispose_resources(resources: anyref, completion_kind: i32, completion_value: anyref) {
            let state: DisposableStackRecord = fs_disposable_stack_record(resources);
            if state.disposed != 0 { return; }
            state.disposed = 1;
            let mut current: anyref = state.resources;
            state.resources = null;
            let mut completion_error: anyref = completion_value;
            let mut has_completion_error: i32 = completion_kind == 2;
            while ref_test!(current, DisposableResource) {
                let resource: DisposableResource = current as DisposableResource;
                current = resource.next;
                try {
                    if resource.kind == 0 {
                        call_function(resource.method, resource.value, create_arguments_0(), null);
                    } else if resource.kind == 1 {
                        fs_call_explicit(resource.method as Function, null, create_arguments_1(resource.value), null);
                    } else {
                        fs_call_explicit(resource.method as Function, null, create_arguments_0(), null);
                    }
                } catch(JSException, dispose_error: anyref) {
                    if has_completion_error {
                        completion_error = call_function(
                            fs_suppressed_error_constructor as Function,
                            null,
                            create_arguments_2(dispose_error, completion_error),
                            null,
                        );
                    } else {
                        completion_error = dispose_error;
                        has_completion_error = 1;
                    }
                }
            }

            if has_completion_error {
                throw!(JSException, completion_error);
            }
        }

        fn get_value_of_property(property_arg: anyref, target: anyref) -> anyref {
            if ref_test!(property_arg, Property) {
                let property: Property = property_arg as Property;
                if ref_test!(property.value, AccessorMethod) {
                    let accessor: AccessorMethod = property.value as AccessorMethod;
                    if ref_test!(accessor.get, null) { return null; }
                    let function: Function = accessor.get as Function;
                    let value: anyref = call_function(function, target, create_arguments_0(), null);
                    return value;
                } else {
                    return property.value;
                }
            }

            return null;
        }

        fn to_string(value: anyref) -> String {
            return ToString(value);
        }

        fn fs_assignment_rejected() {
            if global_strict_mode != 0 {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot assign to property")));
            }
        }

        fn set_property_value_sym(target: anyref, key: Symbol, value: anyref) {
            // TODO: this code is almost the same as set_property_value
            let property: Nullable<Property> = get_own_property_sym(target, key);
            let value_property: Property;
            if ref_test!(property, null) {
                let inherited: Nullable<Property> = get_property_sym(target, key);
                if !ref_test!(inherited, null) {
                    let inherited_property: Property = inherited as Property;
                    if ref_test!(inherited_property.value, AccessorMethod) {
                        let setter: Nullable<Function> = (inherited_property.value as AccessorMethod).set;
                        if ref_test!(setter, null) { fs_assignment_rejected(); }
                        else { call_function(setter as Function, target, create_arguments_1(value), null); }
                        return;
                    }
                    if inherited_property.flags & PROPERTY_WRITABLE == 0 { fs_assignment_rejected(); return; }
                }
                if !fs_is_extensible(target) { fs_assignment_rejected(); return; }
                value_property = create_property(value);
                if ref_test!(target, Object) {
                    propertymap_set_sym((target as Object).properties, key, value_property);
                    return;
                }

                if ref_test!(target, ArgumentsObject) { propertymap_set_sym(fs_arguments_properties(target as ArgumentsObject), key, value_property); return; }

            if ref_test!(target, Function) {
                    propertymap_set_sym(fs_function_properties(target as Function), key, value_property);
                    return;
                }

                if ref_test!(target, Promise) {
                    propertymap_set_sym(fs_promise_properties(target as Promise), key, value_property);
                    return;
                }

                if ref_test!(target, Generator) {
                    propertymap_set_sym((target as Generator).properties, key, value_property);
                    return;
                }

                if ref_test!(target, AsyncGenerator) {
                    propertymap_set_sym((target as AsyncGenerator).properties, key, value_property);
                    return;
                }

                if ref_test!(target, Array) {
                    propertymap_set_sym(fs_array_properties(target as Array), key, value_property);
                    return;
                }

                if ref_test!(target, GlobalThis) {
                    propertymap_set_sym((target as GlobalThis).properties, key, value_property);
                    // TODO: need to implement this
                    // eclare_variable(global_scope as Scope, key, value_property.value, VARIABLE_VAR);
                    return;
                }
            } else {
                value_property = property as Property;
                if ref_test!(value_property.value, AccessorMethod) {
                    let accessor: AccessorMethod = value_property.value as AccessorMethod;
                    if ref_test!(accessor.set, null) { fs_assignment_rejected(); }
                    else { call_function(accessor.set as Function, target, create_arguments_1(value), null); }
                } else {
                    if value_property.flags & PROPERTY_WRITABLE == 0 { fs_assignment_rejected(); return; }
                    value_property.value = value;
                }
                return;
            }

            throw!(JSException, create_string_from_array("could not set property by symbol"));
        }

        fn set_property_value_str(target: anyref, name: anyref, value: anyref) {
            // TODO: this code is almost the same as set_property_str. We should
            // extract the code that fetches an offset to a separate function
            let offset: i32 = 0;
            let name_str: String = String {
                data: [0; 0],
                length: 0
            };

            if ref_test!(name, String) {
                offset = get_data_offset_str((name as String).data);
                if offset == 0 {
                    name_str = name as String;
                }
            } else if ref_test!(name, StaticString) {
                offset = get_data_offset_static_str(name as StaticString);
                if offset == 0 {
                    name_str = convert_static_string_to_string(name as StaticString);
                }
            } else {
                name_str = to_string(name);
                offset = get_data_offset_str(name_str.data);
            }

            if offset == 0 {
                current_string_lookup = name_str;
            }

            set_property_value(target, offset, value);
        }

        fn convert_to_string(value: anyref) -> String {
            let data: I32Array = [0; 0];

            if ref_test!(value, null) {
                data = "undefined";
            } else if ref_test!(value, String) {
                data = (value as String).data;
            } else if ref_test!(value, StaticString) {
                data = convert_static_string_to_string(value as StaticString).data;
            } else if ref_test!(value, Number) {
                data = number_to_string_raw(value as Number).data;
            } else {
                throw!(JSException, create_string_from_array("Can't convert value to string"));
            }

            return String {
                data: data,
                length: len!(data)
            };
        }

        fn get_own_property(target: anyref, name: i32) -> Nullable<Property> {
            let mut result: Nullable<Property> = null;

            if name == data!("length") && (ref_test!(target, String) || ref_test!(target, StaticString)) {
                return Property { value: new_number(fs_regex_string_length(target) as f64), flags: 0, key: 0 };
            }
            // Frozen dense slots remain compact. Synthesize their descriptor
            // only for reflective or inherited-property lookup.
            if ref_test!(target, Array) {
                let frozen_array: Array = target as Array;
                if frozen_array.length_writable & 6 != 0 {
                    let frozen_text: Nullable<String> = null;
                    if name == 0 { frozen_text = current_string_lookup; }
                    else { frozen_text = offset_to_string(name); }
                    if !ref_test!(frozen_text, null) {
                        let frozen_index: i64 = fs_array_index_key(frozen_text as String);
                        if frozen_index >= (0 as i64) && frozen_index < (2147483647 as i64) {
                            if is_array_element_available(frozen_array, frozen_index as i32) {
                                let frozen_data: AnyrefArray = frozen_array.array;
                                let flags: i32 = PROPERTY_ENUMERABLE;
                                if frozen_array.length_writable & 2 == 0 { flags = flags | PROPERTY_WRITABLE; }
                                return Property { value: frozen_data[frozen_index as i32], flags: flags, key: 0 };
                            }
                        }
                    }
                }
            }
            if ref_test!(target, Object) {
                let object: Object = target as Object;
                let inner: anyref = object.value;
                if !ref_test!(inner, null) {
                    if ref_test!(inner, String) || ref_test!(inner, StaticString) {
                        let intrinsic: Nullable<Property> = fs_string_exotic_named_property(object, name);
                        if !ref_test!(intrinsic, null) { return intrinsic; }
                    }
                }
            }
            // A function's initial `name` can live directly in its existing
            // properties slot. Reads and descriptor queries avoid allocating
            // a PropertyMap until another property or reflection needs it.
            if ref_test!(target, Function) && name == data!("name") {
                let function: Function = target as Function;
                if !ref_test!(function.properties, null)
                    && !ref_test!(function.properties, PropertyMap)
                {
                    return Property {
                        value: function.properties,
                        flags: PROPERTY_CONFIGURABLE,
                        key: 0,
                    };
                }
            }

            if fs_is_uint8array(target) {
                let text: Nullable<String> = null;
                if name == 0 { text = current_string_lookup; }
                else { text = offset_to_string(name); }
                if !ref_test!(text, null) {
                    let index: i64 = fs_uint8array_index_key(text as String);
                    if index != (-1 as i64) {
                        let view: Uint8ArrayRecord = fs_uint8array_record(target);
                        if !fs_uint8array_valid_index(view, index) { return null as Nullable<Property>; }
                        return create_property(fs_uint8array_get_index(view, index as f64));
                    }
                }
            }

            if ref_test!(target, Array) && name == data!("length") {
                let flags: i32 = 0;
                if ((target as Array).length_writable & 1) != 0 { flags = PROPERTY_WRITABLE; }
                return Property {
                    value: new_number((target as Array).length as f64),
                    flags: flags,
                    key: 0
                };
            }

            let properties: Nullable<PropertyMap> = get_propertymap(target);
            if !ref_test!(properties, null) {
                result = propertymap_get(properties as PropertyMap, name);
            }

            if ref_test!(result, null) {
                return null as Nullable<Property>;
            }

            return result;
        }

        fn get_property(target: anyref, name: i32) -> Nullable<Property> {
            let mut current: anyref = target;
            let result: Nullable<Property>;
            let object: Object;
            while !ref_test!(current, null) {
                // Ordinary objects provide both fields after one type check.
                // Keep exotic own properties (such as Array.length) and
                // primitive prototype dispatch in the existing helpers.
                if ref_test!(current, Object) {
                    object = current as Object;
                    result = null;
                    let inner: anyref = object.value;
                    if !ref_test!(inner, null) {
                        if ref_test!(inner, String) || ref_test!(inner, StaticString) { result = fs_string_exotic_named_property(object, name); }
                    }
                    if ref_test!(result, null) { result = propertymap_get(object.properties, name); }
                    if ref_test!(result, null) { current = object.own_prototype; }
                } else {
                    result = get_own_property(current, name);
                    if ref_test!(result, null) { current = get_own_prototype(current); }
                }
                if !ref_test!(result, null) {
                    // Reading a method must not bind or mutate the Function.
                    // Call sites and accessors pass their receiver explicitly.
                    return result;
                }
            }
            return null;
        }

        fn clone_interner(maybe_interner: Nullable<Interner>) -> Nullable<Interner> {
            if ref_test!(maybe_interner, null) { return null; }
            let interner: Interner = maybe_interner as Interner;
            let names: InternedStringArray = fs_empty_interned_strings;
            if interner.length != 0 {
                names = [null; interner.length];
                // Entries contain only immutable name/offset fields. The
                // private array preserves independent deletion and insertion.
                array_copy(InternedStringArray, InternedStringArray, names, 0, interner.entries, 0, interner.length);
            }
            let symbol_entries: SymPropertyEntriesArray = fs_empty_symbol_entries;
            if interner.sym_size != 0 { symbol_entries = [null; interner.sym_size]; }
            let new_interner: Interner = Interner {
                entries: names,
                length: interner.length,
                current_offset: interner.current_offset,
                sym_entries: symbol_entries,
                sym_size: interner.sym_size,
                // A map clone copies only public property storage. Private
                // brands belong to the original object and must not transfer.
                private_brands: fs_empty_private_brands,
            };
            let old_symbol_entries: SymPropertyEntriesArray = interner.sym_entries;
            let i: i32 = 0;
            while i < interner.sym_size {
                let maybe_entry: Nullable<SymPropertyMapEntry> = old_symbol_entries[i];
                if !ref_test!(maybe_entry, null) {
                    let entry: SymPropertyMapEntry = maybe_entry as SymPropertyMapEntry;
                    // Symbol entries and their descriptors are mutable.
                    symbol_entries[i] = SymPropertyMapEntry {
                        key: entry.key,
                        value: Property { value: entry.value.value, flags: entry.value.flags, key: 0 }
                    };
                }
                i += 1;
            }
            return new_interner;
        }

        fn clone_propertymap(map: PropertyMap) -> PropertyMap {
            if !ref_test!(map.shape, null) {
                let values: PropertyValuesArray = fs_empty_property_values;
                if map.size != 0 {
                    values = [null; map.size];
                    array_copy(PropertyValuesArray, PropertyValuesArray, values, 0, map.values, 0, map.size);
                }
                return PropertyMap {
                    key_filter: map.key_filter,
                    entries: fs_empty_property_entries,
                    size: map.size,
                    interner: null,
                    identity: 0,
                    shape: map.shape,
                    values: values,
                };
            }
            let string_entries: PropertyEntriesArray = fs_empty_property_entries;
            if map.size != 0 { string_entries = [null; map.size]; }
            let new_propertymap: PropertyMap = PropertyMap {
                key_filter: map.key_filter,
                entries: string_entries,
                size: map.size,
                interner: clone_interner(map.interner),
                identity: 0,
                shape: null,
                values: fs_empty_property_values,
            };
            let entries: PropertyEntriesArray = map.entries;
            let i: i32 = 0;
            while i < map.size {
                let maybe_entry: Nullable<Property> = entries[i];
                if !ref_test!(maybe_entry, null) {
                    let entry: Property = maybe_entry as Property;
                    string_entries[i] = Property {
                        value: entry.value, flags: entry.flags, key: entry.key
                    };
                }
                i += 1;
            }
            return new_propertymap;
        }

        fn clone(target: anyref) -> anyref {
            let mut result: Nullable<Property> = null;
            let promise: Promise;
            let function: Function;
            let object: Object;
            let property: Property;

            if ref_test!(target, Object) {
                object = target as Object;
                return Object {
                    properties: clone_propertymap(object.properties),
                    own_prototype: object.own_prototype,
                    value: object.value
                };
            } else if ref_test!(target, ArgumentsObject) {
                let args: ArgumentsObject = target as ArgumentsObject;
                return Object { properties: clone_propertymap(fs_arguments_properties(args)), own_prototype: args.own_prototype, value: null };
            } else if ref_test!(target, Function) {
                function = target as Function;
                return Function {
                    scope: function.scope,
                    func: function.func,
                    this: function.this,
                    home_object: function.home_object,
                    properties: clone_propertymap(fs_function_properties(function)),
                    own_prototype: function.own_prototype,
                    builtin: function.builtin,
                    strict: function.strict,
                };
            } else if ref_test!(target, Promise) {
                promise = target as Promise;
            } else if ref_test!(target, GlobalThis) {
                let global_this: GlobalThis = target as GlobalThis;
            } else if ref_test!(target, Array) {
                let array: Array = target as Array;
            }

            return target;
        }

        fn coalesce(arg1: anyref, arg2: anyref) -> anyref {
            if !ref_test!(arg1, null) {
                return arg1;
            }

            return arg2;
        }

        fn get_array_rest(obj: anyref, i: i32) -> anyref {
            let mut j: i32 = i;
            let length: i32;
            if ref_test!(obj, Array) {
                let array: AnyrefArray = (obj as Array).array;
                length = (obj as Array).length;
                if i < length {
                    let new_array: Array = create_array(length - i);
                    let new_array_array: AnyrefArray = new_array.array;
                    while j < length {
                        new_array_array[j - i] = array[j];
                        j += 1;
                    }

                    return new_array;
                }
            }

            return create_array(0);
        }

        fn is_array_element_available(array: Array, i: i32) -> i32 {
            let data: AnyrefArray = array.array;
            if i < array.length && i >= 0 {
                return !is_empty(data[i]);
            }

            return 0;
        }

        fn fs_array_plain_hole_safe(array: Array) -> i32 {
            if fs_array_indexed_prototype_clean == 0 || !ref_test!(array.properties, null) { return 0; }
            if ref_test!(array.own_prototype, Object) && !ref_test!(global_array_prototype, null) {
                return (array.own_prototype as Object) == (global_array_prototype as Object);
            }
            return 0;
        }

        fn fs_invalidate_array_indexed_prototype(target: anyref, name: i32) {
            if fs_array_indexed_prototype_clean == 0 || ref_test!(global_this, null) || !ref_test!(target, Object) { return; }
            let object: Object = target as Object;
            let intrinsic: i32 = 0;
            if !ref_test!(global_array_prototype, null) { if object == (global_array_prototype as Object) { intrinsic = 1; } }
            if !ref_test!(global_object_prototype, null) { if object == (global_object_prototype as Object) { intrinsic = 1; } }
            if !intrinsic { return; }
            let text: Nullable<String> = null;
            if name == 0 { text = current_string_lookup; }
            else { text = offset_to_string(name); }
            if !ref_test!(text, null) {
                if fs_array_index_key(text as String) >= (0 as i64) { fs_array_indexed_prototype_clean = 0; }
            }
        }

        fn get_array_element(obj: anyref, i: i32) -> anyref {
            if ref_test!(obj, Array) {
                let array: AnyrefArray = (obj as Array).array;
                if i >= 0 && i < (obj as Array).length {
                    if !is_empty(array[i]) { return array[i]; }
                }
                if i >= 0 {
                    if fs_array_plain_hole_safe(obj as Array) { return null; }
                    return fs_apply_get_index(obj, i);
                }
            }
            return null;
        }

        fn get_string_character(str: String, i: i32) -> anyref {
            if i < 0 {
                return null;
            }

            let data: I32Array = str.data;
            if i < len!(data) {
                return create_string_from_array([data[i]]);
            }

            return null;
        }

        fn get_arguments_element(arguments: JSArgs, i: i32) -> anyref {
            if i < len!(arguments) {
                return arguments[i];
            }

            return null;
        }

        // A rest parameter gets a fresh Array containing the unconsumed actual
        // arguments. The no-rest path stays allocation-free; here we allocate
        // only the observable result Array and its dense backing storage.
        fn get_arguments_rest(arguments: JSArgs, start: i32) -> Array {
            let count: i32 = len!(arguments) - start;
            if count < 0 { count = 0; }
            let result: Array = create_array(count);
            if count != 0 {
                array_copy(AnyrefArray, JSArgs, result.array, 0, arguments, start, count);
            }
            return result;
        }

        // The compiler proves the key is a JS Number before selecting these
        // entry points. Dense accesses avoid allocating a temporary key box;
        // all other cases retain the generic runtime's behavior below.
        fn fs_get_numeric_index(target: anyref, index: f64) -> anyref {
            if ref_test!(target, ArgumentsObject) {
                let args: ArgumentsObject = target as ArgumentsObject;
                if ref_test!(args.properties, null) {
                    let values: JSArgs = args.values as JSArgs;
                    if index >= 0.0 && index < len!(values) as f64 && index == floor!(index) {
                        return values[index as i32];
                    }
                }
            }
            if ref_test!(target, Array) {
                let array: Array = target as Array;
                if index >= 0.0 && index < array.length as f64 && index == floor!(index) {
                    let data: AnyrefArray = array.array;
                    let value: anyref = data[index as i32];
                    if is_empty(value) {
                        if fs_array_plain_hole_safe(array) { return null; }
                        return fs_apply_get_index(target, index as i32);
                    }
                    return value;
                }
            }
            if fs_is_uint8array(target) { return fs_uint8array_get_index(fs_uint8array_record(target), index); }
            return get_property_or_array_value(target, new_number(index));
        }

        fn fs_set_numeric_index(target: anyref, index: f64, value: anyref) {
            if ref_test!(target, Array) {
                let array: Array = target as Array;
                if index >= 0.0 && index < array.length as f64 && index == floor!(index) {
                    let data: AnyrefArray = array.array;
                    if !is_empty(data[index as i32]) && array.length_writable & 2 != 0 { fs_assignment_rejected(); return; }
                    if !is_empty(data[index as i32]) || fs_array_plain_hole_safe(array) {
                        data[index as i32] = value;
                        return;
                    }
                }
            }
            if fs_is_uint8array(target) { fs_uint8array_set_index(fs_uint8array_record(target), index, value); return; }
            set_property_or_array_value(target, new_number(index), value);
        }

        fn get_property_or_array_value(target: anyref, prop_name: anyref) -> anyref {
            // The key expression has already run, but its ToPropertyKey
            // conversion must follow the null/undefined receiver check.
            if is_null_or_undefined(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot read property of null or undefined")));
            }
            if ref_test!(target, ArgumentsObject) && ref_test!(prop_name, Number) {
                let args_index: f64 = (prop_name as Number).value;
                let args: ArgumentsObject = target as ArgumentsObject;
                if ref_test!(args.properties, null) {
                    let values: JSArgs = args.values as JSArgs;
                    if args_index >= 0.0 && args_index < len!(values) as f64 && args_index == floor!(args_index) {
                        return values[args_index as i32];
                    }
                }
            }
            // Symbols are property keys even on primitive string receivers;
            // they must never enter numeric-index conversion.
            if ref_test!(prop_name, Symbol) {
                return get_property_value_sym(target, prop_name as Symbol);
            }
            // Numeric in-bounds indices need no property-key conversion. Check
            // the range before this path's i32 conversion. Other keys retain
            // the generic runtime's behavior and compatibility limits.
            if ref_test!(target, Array) && ref_test!(prop_name, Number) {
                let fast_array: Array = target as Array;
                let fast_index: f64 = (prop_name as Number).value;
                if fast_index >= 0.0 && fast_index < fast_array.length as f64 && fast_index == floor!(fast_index) {
                    let fast_data: AnyrefArray = fast_array.array;
                    let fast_value: anyref = fast_data[fast_index as i32];
                    if is_empty(fast_value) {
                        if fs_array_plain_hole_safe(fast_array) { return null; }
                        return fs_apply_get_index(target, fast_index as i32);
                    }
                    return fast_value;
                }
                let dense_limit: f64 = 2147483647.0;
                if fast_index >= 0.0 && fast_index < dense_limit && fast_index == floor!(fast_index) {
                    return get_array_element(target, fast_index as i32);
                }
            }

            if ref_test!(target, Array) && !ref_test!(prop_name, Symbol) {
                // Array indexing is based on canonical property keys, not
                // numeric coercion: true, "01", and objects returning Symbols
                // must remain distinct from numeric element 1.
                let key: anyref = ToPropertyKey(prop_name);
                if ref_test!(key, Symbol) { return get_property_value_sym(target, key as Symbol); }
                let index: i64 = fs_array_index_key(key as String);
                if index >= (0 as i64) && index < (2147483647 as i64) {
                    return get_array_element(target, index as i32);
                }
                return get_property_value_str(target, key as String);
            }

            if ref_test!(target, StaticString) {
                target = convert_static_string_to_string(target as StaticString);
            }

            if ref_test!(target, String) {
                let key: anyref = ToPropertyKey(prop_name);
                if ref_test!(key, Symbol) { return get_property_value_sym(target, key as Symbol); }
                let index: i64 = fs_array_index_key(key as String);
                if index >= (0 as i64) && index < (2147483647 as i64) {
                    return get_string_character(target as String, index as i32);
                }
                return get_property_value_str(target, key as String);
            }

            if fs_is_uint8array(target) {
                let key: anyref = ToPropertyKey(prop_name);
                if ref_test!(key, Symbol) { return get_property_value_sym(target, key as Symbol); }
                let index: i64 = fs_uint8array_index_key(key as String);
                if index == (-2 as i64) { return null; }
                if index >= (0 as i64) { return fs_uint8array_get_index(fs_uint8array_record(target), index as f64); }
                return get_property_value_str(target, key as String);
            }

            // All remaining primitive receivers use their intrinsic
            // prototypes, just as named property access does.
            let converted_prop_name: anyref = ToPropertyKey(prop_name);
            if ref_test!(converted_prop_name, Symbol) {
                return get_property_value_sym(target, converted_prop_name as Symbol);
            } else {
                return get_property_value_str(target, converted_prop_name as String);
            }
            return null;
        }

        fn set_property_or_array_value(target: anyref, prop_name: anyref, value: anyref) {
            // PutValue checks the receiver before converting a computed key.
            // The reference and assigned value have already been evaluated.
            if is_null_or_undefined(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot set property of null or undefined")));
            }
            // Only existing dense storage is handled here. Growth and other
            // property keys keep the generic path below.
            if ref_test!(target, Array) && ref_test!(prop_name, Number) {
                let fast_array: Array = target as Array;
                let fast_index: f64 = (prop_name as Number).value;
                if fast_index >= 0.0 && fast_index < fast_array.length as f64 && fast_index == floor!(fast_index) {
                    let fast_data: AnyrefArray = fast_array.array;
                    if !is_empty(fast_data[fast_index as i32]) && fast_array.length_writable & 2 != 0 { fs_assignment_rejected(); return; }
                    if !is_empty(fast_data[fast_index as i32]) || fs_array_plain_hole_safe(fast_array) {
                        fast_data[fast_index as i32] = value;
                        return;
                    }
                    set_array_element(target, fast_index as i32, value);
                    return;
                }
                let dense_limit: f64 = 2147483647.0;
                if fast_index >= 0.0 && fast_index < dense_limit && fast_index == floor!(fast_index) {
                    set_array_element(target, fast_index as i32, value);
                    return;
                }
            }

            if ref_test!(target, Array) && !ref_test!(prop_name, Symbol) {
                let key: anyref = ToPropertyKey(prop_name);
                if ref_test!(key, Symbol) { set_property_value_sym(target, key as Symbol, value); return; }
                let index: i64 = fs_array_index_key(key as String);
                if index >= (0 as i64) && index < (2147483647 as i64) {
                    set_array_element(target, index as i32, value);
                    return;
                }
                set_property_value_str(target, key as String, value);
                return;
            }

            if fs_is_uint8array(target) {
                let key: anyref = ToPropertyKey(prop_name);
                if ref_test!(key, Symbol) { set_property_value_sym(target, key as Symbol, value); return; }
                let index: i64 = fs_uint8array_index_key(key as String);
                if index == (-2 as i64) { fs_uint8array_set_index(fs_uint8array_record(target), -1 as f64, value); return; }
                if index >= (0 as i64) { fs_uint8array_set_index(fs_uint8array_record(target), index as f64, value); return; }
                set_property_value_str(target, key as String, value);
                return;
            }

            if is_object(target) {
                let converted_prop_name: anyref = ToPropertyKey(prop_name);

                if ref_test!(converted_prop_name, Symbol) {
                    set_property_value_sym(target, converted_prop_name as Symbol, value);
                    return;
                } else {
                    set_property_value_str(target, converted_prop_name as String, value);
                    return;
                }
            }

            // TODO: do we have to throw an error here? It looks like it just silently ignores on
            // primitives
        }

        fn set_array_element(target: anyref, index: i32, value: anyref) {
            let array: Array = target as Array;
            if index >= 0 && index < array.length {
                let data: AnyrefArray = array.array;
                if !is_empty(data[index]) {
                    if array.length_writable & 2 != 0 { fs_assignment_rejected(); return; }
                    data[index] = value;
                    return;
                }
            }
            // A pristine intrinsic chain has no indexed descriptors, so new
            // dense elements need neither a key nor a descriptor allocation.
            if index >= 0 && fs_array_plain_hole_safe(array) {
                if index >= array.length {
                    if (array.length_writable & 1) == 0 { fs_assignment_rejected(); return; }
                    array_set_length(array, index + 1);
                }
                let data: AnyrefArray = array.array;
                data[index] = value;
                return;
            }
            // Holes and descriptor-backed indices must honor inherited setters
            // and receiver semantics. Populated dense cells remain allocation-free.
            let key: String = NumberToString(new_number(index as f64), 10);
            if !fs_reflect_set(target, key, value, target) { fs_assignment_rejected(); }
        }

        // CreateDataProperty on private fresh Promise result arrays. Direct
        // dense storage is safe because these callers own the arrays and no
        // inherited setter can intercept an indexed write.
        fn fs_create_array_data_property(array: Array, index: i32, value: anyref) {
            if index < 0 { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Invalid array index"))); }
            if index >= array.length { array_set_length(array, index + 1); }
            let data: AnyrefArray = array.array;
            data[index] = value;
        }

        // Append one flat microtask record without consulting Array.prototype.
        fn fs_array_push3_data(array: Array, first: anyref, second: anyref, third: anyref) {
            let index: i32 = array.length;
            if index > 2147483644 { throw!(JSException, create_error(data!("RangeError"), create_string_from_array("Too many microtasks"))); }
            array_set_length(array, index + 3);
            let data: AnyrefArray = array.array;
            data[index] = first;
            data[index + 1] = second;
            data[index + 2] = third;
        }

        fn fs_delete_result(success: i32) -> i31ref {
            if success == 0 && global_strict_mode != 0 {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot delete non-configurable property")));
            }
            return success as i31ref;
        }

        fn fs_delete_super_reference() -> i31ref {
            throw!(JSException, create_error(data!("ReferenceError"), create_string_from_array("Cannot delete a super property")));
            return 0 as i31ref;
        }

        fn fs_delete_property_value(target: anyref, input_key: anyref) -> i31ref {
            let result: i31ref = fs_delete_property_raw(target, input_key);
            return fs_delete_result(result as i32);
        }

        // Report the deletion status independently of the caller's strictness.
        // Reflect.deleteProperty returns false; the delete operator may throw.
        fn fs_delete_property_raw(target: anyref, input_key: anyref) -> i31ref {
            if is_null_or_undefined(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot delete property of null or undefined")));
            }
            let key: anyref = ToPropertyKey(input_key);
            if ref_test!(target, Object) && ref_test!(key, String) {
                if !ref_test!(fs_string_exotic_property(target as Object, key as String), null) {
                    return 0 as i31ref;
                }
            }
            if fs_is_uint8array(target) && ref_test!(key, String) {
                let typed_index: i64 = fs_uint8array_index_key(key as String);
                if typed_index != (-1 as i64) {
                    if fs_uint8array_valid_index(fs_uint8array_record(target), typed_index) { return 0 as i31ref; }
                    return 1 as i31ref;
                }
            }
            let maybe_map: Nullable<PropertyMap> = get_propertymap(target);
            let map: PropertyMap;
            let mut i: i32 = 0;
            let mut size: i32;
            if ref_test!(key, Symbol) {
                if ref_test!(maybe_map, null) { return 1 as i31ref; }
                map = maybe_map as PropertyMap;
                if ref_test!(map.interner, null) { return 1 as i31ref; }
                let cold: Interner = map.interner as Interner;
                let entries: SymPropertyEntriesArray = cold.sym_entries;
                size = cold.sym_size;
                while i < size {
                    if entries[i].key == key as Symbol {
                        if entries[i].value.flags & PROPERTY_CONFIGURABLE == 0 { return 0 as i31ref; }
                        while i + 1 < size { entries[i] = entries[i + 1]; i += 1; }
                        entries[size - 1] = null;
                        cold.sym_size = size - 1;
                        return 1 as i31ref;
                    }
                    i += 1;
                }
                return 1 as i31ref;
            }
            let name: String = key as String;
            let mut offset: i32 = get_data_offset_str(name.data);
            if ref_test!(target, Array) || is_a_string(target) {
                if offset == data!("length") { return 0 as i31ref; }
                let index: i64 = fs_array_index_key(name);
                let mut length: i32;
                if ref_test!(target, Array) { length = (target as Array).length; }
                else { length = ToString(target).length; }
                if index >= (0 as i64) && index < (length as i64) {
                    if is_a_string(target) { return 0 as i31ref; }
                    let own: Nullable<Property> = get_own_property_str(target, name);
                    if ref_test!(own, null) {
                        let data: AnyrefArray = (target as Array).array;
                        let hole: i31ref = 3 as i31ref;
                        data[index as i32] = hole;
                        return 1 as i31ref;
                    }
                    if (own as Property).flags & PROPERTY_CONFIGURABLE == 0 { return 0 as i31ref; }
                    // Descriptor-backed indices must obey configurable and
                    // remove the map entry using the general path below.
                }
            }
            if ref_test!(maybe_map, null) { return 1 as i31ref; }
            map = maybe_map as PropertyMap;
            if offset == 0 {
                offset = get_interned_string(map.interner, name);
                if offset == 0 { return 1 as i31ref; }
            }
            let property: Nullable<Property> = propertymap_get(map, offset);
            if ref_test!(property, null) { return 1 as i31ref; }
            if (property as Property).flags & PROPERTY_CONFIGURABLE == 0 { return 0 as i31ref; }
            delete_property(target, offset);
            return 1 as i31ref;
        }

        fn delete_property(target: anyref, name: i32) {
            let mut result: Nullable<Property> = null;
            let promise: Promise;
            let generator: Generator;
            let async_generator: AsyncGenerator;
            let function: Function;
            let object: Object;
            let property: Property;

            if ref_test!(target, Object) {
                object = target as Object;
                propertymap_delete(object.properties, name);
            } else if ref_test!(target, ArgumentsObject) {
                propertymap_delete(fs_arguments_properties(target as ArgumentsObject), name);
            } else if ref_test!(target, Function) {
                function = target as Function;
                propertymap_delete(fs_function_properties(function), name);
            } else if ref_test!(target, Generator) {
                generator = target as Generator;
                propertymap_delete(generator.properties, name);
            } else if ref_test!(target, AsyncGenerator) {
                async_generator = target as AsyncGenerator;
                propertymap_delete(async_generator.properties, name);
            } else if ref_test!(target, Promise) {
                promise = target as Promise;
                if !ref_test!(promise.properties, null) { propertymap_delete(promise.properties as PropertyMap, name); }
            } else if ref_test!(target, GlobalThis) {
                let global_this: GlobalThis = target as GlobalThis;
                propertymap_delete(global_this.properties, name);
            } else if ref_test!(target, Array) {
                let array: Array = target as Array;
                if !ref_test!(array.properties, null) { propertymap_delete(array.properties as PropertyMap, name); }
            } else if ref_test!(target, Number) {
                // do nothing?
            }
        }

        fn set_property_sym(target: anyref, key: Symbol, property: Property) {
            if ref_test!(target, Object) {
                propertymap_set_sym((target as Object).properties, key, property);
                return;
            }

            if ref_test!(target, ArgumentsObject) { propertymap_set_sym(fs_arguments_properties(target as ArgumentsObject), key, property); return; }

            if ref_test!(target, Function) {
                propertymap_set_sym(fs_function_properties(target as Function), key, property);
                return;
            }

            if ref_test!(target, Promise) {
                propertymap_set_sym(fs_promise_properties(target as Promise), key, property);
                return;
            }

            if ref_test!(target, Generator) {
                propertymap_set_sym((target as Generator).properties, key, property);
                return;
            }

            if ref_test!(target, AsyncGenerator) {
                propertymap_set_sym((target as AsyncGenerator).properties, key, property);
                return;
            }

            if ref_test!(target, Array) {
                propertymap_set_sym(fs_array_properties(target as Array), key, property);
                return;
            }

            if ref_test!(target, GlobalThis) {
                propertymap_set_sym((target as GlobalThis).properties, key, property);
                // TODO: implement this
                // declare_variable(global_scope as Scope, key, property.value, VARIABLE_VAR);
            return;
             }

            throw!(JSException, 9999101 as i31ref);
        }

        fn set_property_str(target: anyref, name: anyref, property: Property) {
            // TODO: this code is almost the same as set_property_value_str. We should
            // extract the code that fetches an offset to a separate function
            let offset: i32 = 0;
            let name_str: String = String {
                data: [0; 0],
                length: 0
            };

            if ref_test!(name, String) {
                offset = get_data_offset_str((name as String).data);
                if offset == 0 {
                    name_str = name as String;
                }
            } else if ref_test!(name, StaticString) {
                offset = get_data_offset_static_str(name as StaticString);
                if offset == 0 {
                    name_str = convert_static_string_to_string(name as StaticString);
                }
            } else {
                let maybe_to_string: Nullable<Property> =
                    get_property_str(name, create_string_from_array("toString"));
                if ref_test!(maybe_to_string, null) {
                    // we can't convert to string
                    throw!(JSException, create_string_from_array("Can't convert property name to string"));
                } else {
                    let to_string: Property = maybe_to_string as Property;
                    if ref_test!(to_string.value, Function) {
                        let result: anyref = call_function(to_string.value as Function, target, create_arguments_0(), null);
                        if ref_test!(result, String) {
                            name_str = result as String;
                            offset = get_data_offset_str(name_str.data);
                        } else if ref_test!(result, StaticString) {
                            offset = get_data_offset_static_str(result as StaticString);
                            if offset == 0 {
                                name_str = convert_static_string_to_string(result as StaticString);
                            }
                        } else {
                            name_str = convert_to_string(result);
                            offset = get_data_offset_str(name_str.data);
                        }
                    } else {
                        // toString is not a function, error out
                        throw!(JSException, create_string_from_array("toString is not a function"));
                    }
                }
            }

            if offset == 0 {
                current_string_lookup = name_str;
            }

            set_property(target, offset, property);
        }

        fn set_property(target: anyref, name: i32, property: Property) {
            fs_invalidate_array_indexed_prototype(target, name);
            if ref_test!(target, Object) {
                propertymap_set((target as Object).properties, name, property);
                return;
            }

            if ref_test!(target, ArgumentsObject) { propertymap_set(fs_arguments_properties(target as ArgumentsObject), name, property); return; }

            if ref_test!(target, Function) {
                propertymap_set(fs_function_properties(target as Function), name, property);
                return;
            }

            if ref_test!(target, Promise) {
                propertymap_set(fs_promise_properties(target as Promise), name, property);
                return;
            }

            if ref_test!(target, Array) {
                propertymap_set(fs_array_properties(target as Array), name, property);
                return;
            }

            if ref_test!(target, Generator) {
                propertymap_set((target as Generator).properties, name, property);
                return;
            }

            if ref_test!(target, AsyncGenerator) {
                propertymap_set((target as AsyncGenerator).properties, name, property);
                return;
            }

            if ref_test!(target, GlobalThis) {
                propertymap_set((target as GlobalThis).properties, name, property);
                return;
            }

            throw!(JSException, 99101 as i31ref);
        }

        fn set_property_value(target: anyref, name: i32, value: anyref) {
            if is_null_or_undefined(target) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot set property of null or undefined")));
            }
            if ref_test!(target, Object) {
                if fs_try_compact_assignment(target as Object, name, value) { return; }
            }
            if ref_test!(target, Array) && name == data!("length") {
                if ((target as Array).length_writable & 1) == 0 { fs_assignment_rejected(); return; }
                ArraySetLength(target as Array, value, 0);
                return;
            }

            let property: Nullable<Property> = get_own_property(target, name);
            let value_property: Property;
            if ref_test!(property, null) {
                // Assignment must invoke an inherited setter with the original
                // receiver, rather than shadowing it with an own data property.
                // Keep the dynamic key alive across the prototype lookup.
                let lookup: Nullable<String> = current_string_lookup;
                let inherited: Nullable<Property> = get_property(target, name);
                if !ref_test!(inherited, null) {
                    let inherited_value: anyref = (inherited as Property).value;
                    if ref_test!(inherited_value, AccessorMethod) {
                        let setter: Nullable<Function> = (inherited_value as AccessorMethod).set;
                        if !ref_test!(setter, null) {
                            call_function(setter as Function, target, create_arguments_1(value), null);
                        } else { fs_assignment_rejected(); }
                        return;
                    }
                    if (inherited as Property).flags & PROPERTY_WRITABLE == 0 { fs_assignment_rejected(); return; }
                }
                current_string_lookup = lookup;
                if !fs_is_extensible(target) { fs_assignment_rejected(); return; }
                value_property = create_property(value);
                set_property(target, name, value_property);
                return;
            } else {
                value_property = property as Property;
                if ref_test!(value_property.value, AccessorMethod) {
                    let accessor: AccessorMethod = value_property.value as AccessorMethod;
                    if !ref_test!(accessor.set, null) {
                        let function: Function = accessor.set as Function;
                        let arguments: JSArgs = create_arguments_1(value);
                        call_function(function, target, arguments, null);
                    } else { fs_assignment_rejected(); }
                } else {
                    if value_property.flags & PROPERTY_WRITABLE == 0 { fs_assignment_rejected(); return; }
                    value_property.value = value;
                }
                return;
            }

            throw!(JSException, 101 as i31ref);
        }

        fn are_strings_eq(first: String, second: String) -> i32 {
            if first.length != second.length {
                return 0;
            }

            let length: i32 = first.length;
            let i: i32 = 0;
            let mut first_data: I32Array;
            let mut second_data: I32Array;
            while i < length {
                first_data = first.data;
                second_data = second.data;
                if first_data[i] != second_data[i] {
                    return 0;
                }
                i += 1;
            }

            return 1;
        }

        fn get_or_create_interned_string(interner: Interner, name: String) -> i32 {
            let mut entries: InternedStringArray = interner.entries;
            let capacity: i32 = len!(entries);
            let mut entry: InternedString;
            let new_size: i32;
            let new_entries: InternedStringArray;
            let length: i32 = interner.length;

            let i: i32 = 0;
            while i < length {
                if !ref_test!(entries[i], null) {
                    entry = entries[i] as InternedString;
                    if are_strings_eq(entry.value, name) {
                        return entry.offset;
                    }
                }
                i += 1;
            }

            // we haven't found the string we were looking for, so let's add it
            if interner.length >= capacity {
                // there is still capacity
                new_size  = capacity * 2;
                if new_size == 0 { new_size = 2; }
                new_entries = [null; new_size];

                // Copy old entries to new array
                i = 0;
                while i < length {
                    new_entries[i] = entries[i];
                    i += 1;
                }

                interner.entries = new_entries;
                entries = new_entries;
            }

            interner.current_offset = interner.current_offset - 1;
            entries[interner.length] = InternedString {
                value: name,
                offset: interner.current_offset
            };
            interner.length = interner.length + 1;

            return interner.current_offset;
        }

        // Compact maps contain only ordinary writable/enumerable/configurable
        // properties with module-known names. Their key layouts are immutable.
        // Descriptor operations transition the same map permanently to entries.
        fn fs_compact_slot(map: PropertyMap, key: i32) -> i32 {
            if key <= 0 || ref_test!(map.shape, null) { return -1; }
            let keys: I32Array = (map.shape as PropertyShape).keys;
            let slot: i32 = 0;
            let cache_slot: i32 = (key ^ (key >> 9)) & 511;
            if fs_lookup_cache_enabled {
                slot = memory::<i32>[fs_property_slots_offset + cache_slot * 4];
                if slot < map.size {
                    if keys[slot] == key { return slot; }
                }
            }
            let possible_key: i64 = map.key_filter & fs_property_key_bit(key);
            if possible_key == (0 as i64) { return -1; }
            slot = 0;
            while slot < map.size {
                if keys[slot] == key {
                    if fs_lookup_cache_enabled { memory::<i32>[fs_property_slots_offset + cache_slot * 4] = slot; }
                    return slot;
                }
                slot += 1;
            }
            return -1;
        }

        fn fs_property_transition(parent: PropertyShape, key: i32) -> Nullable<PropertyShape> {
            let previous_keys: I32Array = parent.keys;
            let size: i32 = len!(previous_keys);
            if size >= 16 { return null; }
            if len!(fs_property_shapes) == 0 {
                fs_property_shapes = [null; 512];
                fs_property_shape_hints = [null; 512];
            }
            let hint: i32 = (key ^ (key >> 9) ^ (parent.id * 131)) & 511;
            let candidate: Nullable<PropertyShape> = fs_property_shape_hints[hint];
            if !ref_test!(candidate, null) {
                if ((candidate as PropertyShape).parent as PropertyShape) == parent && (candidate as PropertyShape).key == key {
                    return candidate;
                }
            }
            let i: i32 = 0;
            while i < fs_property_shape_count {
                candidate = fs_property_shapes[i];
                if ((candidate as PropertyShape).parent as PropertyShape) == parent && (candidate as PropertyShape).key == key {
                    fs_property_shape_hints[hint] = candidate;
                    return candidate;
                }
                i += 1;
            }
            if fs_property_shape_count >= 512 { return null; }
            let keys: I32Array = [0; size + 1];
            array_copy(I32Array, I32Array, keys, 0, parent.keys, 0, size);
            keys[size] = key;
            let shape: PropertyShape = PropertyShape {
                parent: parent, key: key, keys: keys, id: fs_property_shape_count + 1
            };
            fs_property_shapes[fs_property_shape_count] = shape;
            fs_property_shape_count += 1;
            fs_property_shape_hints[hint] = shape;
            return shape;
        }

        fn fs_compact_store(map: PropertyMap, key: i32, value: anyref) -> i32 {
            if key <= 0 || ref_test!(map.shape, null) || ref_test!(value, AccessorMethod) { return 0; }
            let slot: i32 = fs_compact_slot(map, key);
            let values: PropertyValuesArray = map.values;
            if slot >= 0 { values[slot] = value; return 1; }
            let next: Nullable<PropertyShape> = fs_property_transition(map.shape as PropertyShape, key);
            if ref_test!(next, null) { return 0; }
            let size: i32 = map.size;
            let capacity: i32 = len!(values);
            if size >= capacity {
                let new_capacity: i32 = capacity * 2;
                if new_capacity == 0 { new_capacity = 3; }
                if new_capacity > 16 { new_capacity = 16; }
                let grown: PropertyValuesArray = [null; new_capacity];
                array_copy(PropertyValuesArray, PropertyValuesArray, grown, 0, values, 0, size);
                map.values = grown;
                values = grown;
            }
            values[size] = value;
            map.shape = next;
            map.size = size + 1;
            map.key_filter = map.key_filter | fs_property_key_bit(key);
            return 1;
        }

        fn fs_materialize_propertymap(map: PropertyMap) {
            if ref_test!(map.shape, null) { return; }
            let keys: I32Array = (map.shape as PropertyShape).keys;
            let values: PropertyValuesArray = map.values;
            let entries: PropertyEntriesArray = fs_empty_property_entries;
            if map.size != 0 { entries = [null; map.size]; }
            let i: i32 = 0;
            while i < map.size {
                entries[i] = Property { value: values[i], flags: 7, key: keys[i] };
                i += 1;
            }
            map.entries = entries;
            map.shape = null;
            map.values = fs_empty_property_values;
        }

        fn fs_get_compact_property_value(target: anyref, name: i32) -> anyref {
            let current: anyref = target;
            while ref_test!(current, Object) {
                let object: Object = current as Object;
                let inner: anyref = object.value;
                if !ref_test!(inner, null) {
                    if ref_test!(inner, String) || ref_test!(inner, StaticString) {
                        let intrinsic: Nullable<Property> = fs_string_exotic_named_property(object, name);
                        if !ref_test!(intrinsic, null) { return get_value_of_property(intrinsic, target); }
                    }
                }
                let map: PropertyMap = object.properties;
                if ref_test!(map.shape, null) { break; }
                let slot: i32 = fs_compact_slot(map, name);
                if slot >= 0 { let values: PropertyValuesArray = map.values; return values[slot]; }
                current = (current as Object).own_prototype;
            }
            if ref_test!(current, null) { return null; }
            let property: Nullable<Property> = get_property(current, name);
            if !ref_test!(property, null) { return get_value_of_property(property, target); }
            return null;
        }

        // HasProperty distinguishes undefined from an absent key without
        // allocating a descriptor or invoking an accessor's getter.
        fn fs_has_named_property(target: anyref, name: i32) -> i32 {
            let current: anyref = target;
            while ref_test!(current, Object) {
                let object: Object = current as Object;
                let inner: anyref = object.value;
                if !ref_test!(inner, null) {
                    if ref_test!(inner, String) || ref_test!(inner, StaticString) {
                        if !ref_test!(fs_string_exotic_named_property(object, name), null) { return 1; }
                    }
                }
                let map: PropertyMap = object.properties;
                if ref_test!(map.shape, null) { break; }
                if fs_compact_slot(map, name) >= 0 { return 1; }
                current = (current as Object).own_prototype;
            }
            if ref_test!(current, null) { return 0; }
            return !ref_test!(get_property(current, name), null);
        }

        fn fs_try_compact_assignment(target: Object, name: i32, value: anyref) -> i32 {
            let inner: anyref = target.value;
            if !ref_test!(inner, null) {
                if ref_test!(inner, String) || ref_test!(inner, StaticString) {
                    if !ref_test!(fs_string_exotic_named_property(target, name), null) { fs_assignment_rejected(); return 1; }
                }
            }
            fs_invalidate_array_indexed_prototype(target, name);
            let map: PropertyMap = target.properties;
            if ref_test!(map.shape, null) { return 0; }
            if ref_test!(value, AccessorMethod) { fs_materialize_propertymap(map); return 0; }
            let slot: i32 = fs_compact_slot(map, name);
            if slot >= 0 { let values: PropertyValuesArray = map.values; values[slot] = value; return 1; }
            let lookup: Nullable<String> = current_string_lookup;
            let parent: anyref = target.own_prototype;
            if !ref_test!(parent, null) {
                let inherited: Nullable<Property> = get_property(parent, name);
                if !ref_test!(inherited, null) {
                    let inherited_value: anyref = (inherited as Property).value;
                    if ref_test!(inherited_value, AccessorMethod) {
                        let setter: Nullable<Function> = (inherited_value as AccessorMethod).set;
                        if !ref_test!(setter, null) {
                            call_function(setter as Function, target, create_arguments_1(value), null);
                        } else { fs_assignment_rejected(); }
                        return 1;
                    }
                    if (inherited as Property).flags & PROPERTY_WRITABLE == 0 { fs_assignment_rejected(); return 1; }
                }
            }
            current_string_lookup = lookup;
            if map.identity < 0 { fs_assignment_rejected(); return 1; }
            if fs_compact_store(map, name, value) { return 1; }
            fs_materialize_propertymap(map);
            return 0;
        }

        fn fs_compact_property_names(target: anyref, map: PropertyMap, own: i32, flags: i32) -> StringArray {
            let own_count: i32 = 0;
            if flags == 0 || (flags & 7) != 0 { own_count = map.size; }
            let parent: anyref = get_own_prototype(target);
            let inherited: StringArray = [];
            if own == 0 && !ref_test!(parent, null) { inherited = get_enumerable_property_names(parent); }
            let names: StringArray = [null; own_count + len!(inherited)];
            let keys: I32Array = (map.shape as PropertyShape).keys;
            let i: i32 = 0;
            while i < own_count { names[i] = get_property_name(map, keys[i]); i += 1; }
            let j: i32 = 0;
            while j < len!(inherited) { names[i] = inherited[j]; i += 1; j += 1; }
            return fs_order_ordinary_property_names(target, names, own_count);
        }

        fn fs_compact_enumerable_values(target: anyref, map: PropertyMap) -> AnyrefArray {
            let parent: anyref = get_own_prototype(target);
            let inherited: AnyrefArray = [];
            if !ref_test!(parent, null) { inherited = get_enumerable_values(parent); }
            let values: AnyrefArray = [null; map.size + len!(inherited)];
            let i: i32 = 0;
            let own_values: PropertyValuesArray = map.values;
            while i < map.size { values[i] = own_values[i]; i += 1; }
            let j: i32 = 0;
            while j < len!(inherited) { values[i] = inherited[j]; i += 1; j += 1; }
            return values;
        }

        fn propertymap_set_sym(map: PropertyMap, key: Symbol, value: Property) {
            fs_materialize_propertymap(map);
            if ref_test!(map.interner, null) { map.interner = create_interner(); }
            let cold: Interner = map.interner as Interner;
            let entries: SymPropertyEntriesArray = cold.sym_entries;
            let size: i32 = cold.sym_size;
            let i: i32 = 0;
            while i < size {
                let entry: SymPropertyMapEntry = entries[i] as SymPropertyMapEntry;
                if entry.key == key { entry.value = value; return; }
                i += 1;
            }
            let capacity: i32 = len!(entries);
            if size >= capacity {
                let next: i32 = capacity * 2;
                if next == 0 { next = 2; }
                let grown: SymPropertyEntriesArray = [null; next];
                array_copy(SymPropertyEntriesArray, SymPropertyEntriesArray, grown, 0, entries, 0, size);
                cold.sym_entries = grown;
                entries = grown;
            }
            // Updating an existing symbol needs no new entry wrapper.
            entries[size] = SymPropertyMapEntry { key: key, value: value };
            cold.sym_size = size + 1;
        }

        fn propertymap_set(map: PropertyMap, key_param: i32, value: Property) -> i32 {
            if value.flags == 7 && !ref_test!(value.value, AccessorMethod) {
                if fs_compact_store(map, key_param, value.value) { return key_param; }
            }
            fs_materialize_propertymap(map);
            let key: i32 = key_param;
            if key == 0 {
                if ref_test!(map.interner, null) { map.interner = create_interner(); }
                key = get_or_create_interned_string(map.interner as Interner, current_string_lookup as String);
            }

            let entries: PropertyEntriesArray = map.entries;
            let size: i32 = map.size;
            let slot: i32 = 0;
            while slot < size {
                if (entries[slot] as Property).key == key { break; }
                slot += 1;
            }

            // An accessor update can pass the descriptor already in this map.
            if slot < size {
                if (entries[slot] as Property) == value { return key; }
            }
            let stored: Property = value;
            if value.key == 0 {
                value.key = key;
            } else {
                // Never re-key a published descriptor. Map-local interned keys
                // can differ even for the same spelling in different objects.
                stored = Property { value: value.value, flags: value.flags, key: key };
            }

            if slot < size {
                entries[slot] = stored;
                return key;
            }

            let capacity: i32 = len!(entries);
            if size >= capacity {
                let new_size: i32 = capacity * 2;
                if new_size == 0 { new_size = 4; }
                let new_entries: PropertyEntriesArray = [null; new_size];
                let i: i32 = 0;
                while i < size {
                    new_entries[i] = entries[i];
                    i += 1;
                }
                map.entries = new_entries;
                entries = new_entries;
            }
            entries[size] = stored;
            map.size = size + 1;
            map.key_filter = map.key_filter | fs_property_key_bit(key);
            return key;
        }

        fn get_interned_string_by_key(maybe_interner: Nullable<Interner>, key: i32) -> Nullable<String> {
            if ref_test!(maybe_interner, null) { return null; }
            let interner: Interner = maybe_interner as Interner;
            let mut entries: InternedStringArray = interner.entries;
            let length: i32 = interner.length;
            let mut entry: InternedString;

            let i: i32 = 0;
            while i < length {
                if !ref_test!(entries[i], null) {
                    // TODO: not sure why we would ahve a null here
                    entry = entries[i] as InternedString;

                    if key == entry.offset {
                        return entry.value;
                    }

                }
                i += 1;
            }

            return null as Nullable<String>;
        }

        fn get_interned_string(maybe_interner: Nullable<Interner>, name: String) -> i32 {
            if ref_test!(maybe_interner, null) { return 0; }
            let interner: Interner = maybe_interner as Interner;
            let mut entries: InternedStringArray = interner.entries;
            let length: i32 = interner.length;
            let mut entry: InternedString;

            let i: i32 = 0;
            while i < length {
                if !ref_test!(entries[i], null) {
                    // not sure why we would ahve a null here
                    entry = entries[i] as InternedString;
                    if are_strings_eq(entry.value, name) {
                        return entry.offset;
                    }

                }
                i += 1;
            }

            return 0;
        }

        fn propertymap_get_sym(map: PropertyMap, key: Symbol) -> Nullable<Property> {
            if ref_test!(map.interner, null) { return null; }
            let cold: Interner = map.interner as Interner;
            let entries: SymPropertyEntriesArray = cold.sym_entries;
            let i: i32 = 0;
            while i < cold.sym_size {
                if entries[i].key == key { return entries[i].value; }
                i += 1;
            }
            return null as Nullable<Property>;
        }

        fn fs_property_key_bit(key: i32) -> i64 {
            return (1 as i64) << (((key ^ (key >> 9)) & 63) as i64);
        }

        fn propertymap_get(map: PropertyMap, key: i32) -> Nullable<Property> {
            if !ref_test!(map.shape, null) {
                if fs_compact_slot(map, key) < 0 { return null; }
                fs_materialize_propertymap(map);
            }
            let entries: PropertyEntriesArray = map.entries;
            let mut i: i32 = 0;
            let mut cache_slot: i32 = 0;
            let candidate: Property;

            if key == 0 {
                // if key is 0, it means that we haven't found it in interned strings in memory.
                // for now, in order to not have to rewrite a big part of the code, I decided to
                // save the string we look up as a global
                // TODO: remove the need for a global
                key = get_interned_string(map.interner, current_string_lookup as String);
                // there is no such interned string, return null
                if key == 0 {
                    return null as Nullable<Property>;
                }
            }

            if fs_lookup_cache_enabled {
                cache_slot = (key ^ (key >> 9)) & 511;
                i = memory::<i32>[fs_property_slots_offset + cache_slot * 4];
                if i < map.size {
                    candidate = entries[i] as Property;
                    if candidate.key == key {
                        return candidate;
                    }
                }
                i = 0;
            }

            // A missing bit proves absence. Collisions and stale bits from
            // deletions only fall back to the normal scan. Positive slot hits
            // return above without paying for this check.
            if fs_lookup_cache_enabled {
                let possible_key: i64 = map.key_filter & fs_property_key_bit(key);
                if possible_key == (0 as i64) {
                    return null;
                }
            }

            while i < map.size {
                if entries[i].key == key {
                    if fs_lookup_cache_enabled { memory::<i32>[fs_property_slots_offset + cache_slot * 4] = i; }
                    return entries[i];
                }
                i += 1;
            }

            return null as Nullable<Property>;
        }

        fn propertymap_delete(map: PropertyMap, key: i32) {
            if !ref_test!(map.shape, null) && fs_compact_slot(map, key) < 0 { return; }
            fs_materialize_propertymap(map);
            let entries: PropertyEntriesArray = map.entries;
            let mut i: i32 = 0;

            while i < map.size {
                if entries[i].key == key {
                    entries[i] = null;
                    // shift all the elements and reduce size
                    i += 1;
                    while i < map.size {
                        entries[i - 1] = entries[i];
                        i += 1;
                    }
                    map.size = map.size - 1;
                    entries[map.size] = null;
                    // Dynamic names belong to this map, not to its history.
                    // Retaining deleted names makes a long-lived request table
                    // grow and every later insertion scan all completed IDs.
                    if key < 0 && !ref_test!(map.interner, null) {
                        let interner: Interner = map.interner as Interner;
                        let names: InternedStringArray = interner.entries;
                        let j: i32 = 0;
                        while j < interner.length {
                            if (names[j] as InternedString).offset == key {
                                j += 1;
                                while j < interner.length {
                                    names[j - 1] = names[j];
                                    j += 1;
                                }
                                interner.length = interner.length - 1;
                                names[interner.length] = null;
                                // No live map-local keys remain. Reusing the
                                // negative key space is now safe.
                                if interner.length == 0 { interner.current_offset = 0; }
                                break;
                            }
                            j += 1;
                        }
                    }
                    return;
                }
                i += 1;
            }
        }

        fn variablemap_get(map: Scope, key: i32) -> i32 {
            let entries: EntriesArray = map.entries;
            let mut i: i32 = 0;
            let mut cache_slot: i32 = 0;

            if map == (global_scope as Scope) {
                // Object and declarative global bindings may share a name.
                // The lexical record, appended later, must take precedence.
                if fs_lookup_cache_enabled {
                    cache_slot = (key ^ (key >> 9)) & 511;
                    i = memory::<i32>[fs_variable_slots_offset + cache_slot * 4];
                    if i < map.size {
                        if fs_binding_key(entries[i * 2]) == key {
                            if fs_binding_flags(entries[i * 2]) & VARIABLE_GLOBAL_OBJECT == 0 { return i; }
                            let possible: i64 = fs_global_lexical_filter & fs_property_key_bit(key);
                            if possible == (0 as i64) { return i; }
                        }
                    }
                }
                i = map.size;
                while i > 0 {
                    i -= 1;
                    if fs_binding_key(entries[i * 2]) == key {
                        if fs_lookup_cache_enabled { memory::<i32>[fs_variable_slots_offset + cache_slot * 4] = i; }
                        return i;
                    }
                }
                return -1;
            }
            if fs_lookup_cache_enabled {
                cache_slot = (key ^ (key >> 9)) & 511;
                i = memory::<i32>[fs_variable_slots_offset + cache_slot * 4];
                if i < map.size {
                    if fs_binding_key(entries[i * 2]) == key {
                        return i;
                    }
                }
                i = 0;
            }

            while i < map.size {
                if fs_binding_key(entries[i * 2]) == key {
                    if fs_lookup_cache_enabled { memory::<i32>[fs_variable_slots_offset + cache_slot * 4] = i; }
                    return i;
                }
                i += 1;
            }

            return -1;
        }

        fn __await__(p: anyref) -> anyref {
            return null;
        }

        fn __await_drop__() {
        }

        fn __yield__(p: anyref) -> anyref {
            return null;
        }

        fn __yield_drop__() {
        }

        fn call_function(func: anyref, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let function: Function;
            let current_this: anyref;

            if !ref_test!(func, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("TypeError: Can't call a non-function object")));
            }

            function = func as Function;

            if ref_test!(this, null) {
                current_this = function.this;
            } else {
                current_this = this;
            }

            return fs_call_explicit(function, current_this, arguments, meta);
        }

        fn fs_call_explicit(function: Function, this: anyref, arguments: JSArgs, meta: anyref) -> anyref {
            let current_this: anyref = this;
            let previous_function: Nullable<Function> = current_function;
            let previous_home_object: anyref = current_home_object;
            let previous_generator_function: Nullable<Function> = null;
            let is_generator_function: i32 = function.builtin & (1 << 30) != 0;
            current_home_object = function.home_object;
            if is_generator_function {
                previous_generator_function = current_generator_function;
                current_generator_function = function;
            }
            if function.builtin & (1 << 31) != 0 { current_this = function.this; }
            let js_func: JSFunc = function.func;
            // Builtins perform their own receiver checks. Arrows retain their
            // captured receiver, while ordinary sloppy functions substitute
            // globalThis for nullish receivers and box other primitives.
            if ((function.builtin & 1) == 0)
                && ((function.builtin & (1 << 31)) == 0)
                && (function.strict == 0) {
                if is_null_or_undefined(current_this) {
                    current_this = global_this;
                } else if !is_object(current_this) {
                    current_this = ToObject(current_this);
                }
            }
            let previous_strict: i32 = global_strict_mode;
            let result: anyref;
            current_function = function;
            global_strict_mode = function.strict;
            try {
                result = js_func(function.scope, current_this, arguments, meta);
            } catch(JSException, exception: anyref) {
                global_strict_mode = previous_strict;
                current_function = previous_function;
                current_home_object = previous_home_object;
                if is_generator_function {
                    current_generator_function = previous_generator_function;
                }
                throw!(JSException, exception);
            } catch(GeneratorReturn, return_value: anyref) {
                global_strict_mode = previous_strict;
                current_function = previous_function;
                current_home_object = previous_home_object;
                if is_generator_function {
                    current_generator_function = previous_generator_function;
                }
                throw!(GeneratorReturn, return_value);
            }
            global_strict_mode = previous_strict;
            current_function = previous_function;
            current_home_object = previous_home_object;
            if is_generator_function {
                current_generator_function = previous_generator_function;
            }
            return result;
        }

        fn add_strings(str1: String, str2: String) -> String {
            let str1_len: i32 = str1.length;
            let str2_len: i32 = str2.length;
            let str1_data: I32Array = str1.data;
            let str2_data: I32Array = str2.data;

            let total_length: i32 = str1_len + str2_len;
            let new_string_data: I32Array = [0; total_length];

            if fs_string_concat_enabled {
                array_copy(I32Array, I32Array, new_string_data, 0, str1_data, 0, str1_len);
                array_copy(I32Array, I32Array, new_string_data, str1_len, str2_data, 0, str2_len);
            } else {
                let mut i: i32 = 0;
                while i < str1_len {
                    new_string_data[i] = str1_data[i];
                    i += 1;
                }
                i = 0;
                while i < str2_len {
                    new_string_data[str1_len + i] = str2_data[i];
                    i += 1;
                }
            }

            return String {
                data: new_string_data,
                length: total_length
            };
        }

        // Operands have already passed ToPrimitive and ToString. Preserve
        // literal strings in linear memory until copying into the final result.
        fn fs_concat_string_values(left: anyref, right: anyref) -> String {
            if fs_string_concat_enabled == 0 {
                return add_strings(ToString(left), ToString(right));
            }
            if ref_test!(left, StaticString) {
                let first: StaticString = left as StaticString;
                if ref_test!(right, StaticString) {
                    let second: StaticString = right as StaticString;
                    return add_static_strings(first.offset, first.length, second.offset, second.length);
                }
                return add_string_to_static_string(first, right as String);
            }
            if ref_test!(right, StaticString) {
                let second: StaticString = right as StaticString;
                return add_static_string_to_string(left as String, second.offset, second.length);
            }
            return add_strings(left as String, right as String);
        }

        fn is_string(value: anyref) -> i32 {
            return ref_test!(value, String) || ref_test!(value, StaticString);
        }

        // BigInt digits are immutable little-endian base-2^24 limbs. Keep
        // zero canonical and never alter an operand: aliases and unary minus
        // may share its digits. Allocate a larger/trimmed array only when a
        // carry or cancellation changes the canonical length.
        fn fs_bigint_add(left: BigInt, right: BigInt) -> BigInt {
            return fs_bigint_sum_signed(left, right, right.negative);
        }

        fn fs_bigint_sub(left: BigInt, right: BigInt) -> BigInt {
            return fs_bigint_sum_signed(left, right, 1 - right.negative);
        }

        // Bitwise BigInt operations use infinite-width two's complement. An
        // extra sign limb makes finite limb-wise operations equivalent; only
        // negative operands need a temporary two's-complement conversion.
        fn fs_bigint_bitwise(left: BigInt, right: BigInt, operation: i32) -> BigInt {
            let left_digits: I32Array = left.digits;
            let right_digits: I32Array = right.digits;
            let left_len: i32 = len!(left_digits);
            let right_len: i32 = len!(right_digits);
            let width: i32 = left_len;
            if right_len > width { width = right_len; }
            if width == 2147483647 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt is too large")));
            }
            width += 1;
            let left_bits: I32Array = left_digits;
            let right_bits: I32Array = right_digits;
            if left.negative != 0 {
                left_bits = [0; width];
                array_copy(I32Array, I32Array, left_bits, 0, left_digits, 0, left_len);
                let carry: i32 = 1;
                let i: i32 = 0;
                while i < width {
                    let value: i32 = 0xffffff - left_bits[i] + carry;
                    left_bits[i] = value & 0xffffff;
                    carry = value >> 24;
                    i += 1;
                }
            }
            if right.negative != 0 {
                right_bits = [0; width];
                array_copy(I32Array, I32Array, right_bits, 0, right_digits, 0, right_len);
                let carry: i32 = 1;
                let i: i32 = 0;
                while i < width {
                    let value: i32 = 0xffffff - right_bits[i] + carry;
                    right_bits[i] = value & 0xffffff;
                    carry = value >> 24;
                    i += 1;
                }
            }
            let result: I32Array = [0; width];
            let i: i32 = 0;
            while i < width {
                let a: i32 = 0;
                let b: i32 = 0;
                if i < len!(left_bits) { a = left_bits[i]; }
                if i < len!(right_bits) { b = right_bits[i]; }
                if operation == 0 { result[i] = a & b; }
                else if operation == 1 { result[i] = a | b; }
                else { result[i] = a ^ b; }
                i += 1;
            }
            let negative: i32 = 0;
            if (result[width - 1] & 0x800000) != 0 {
                negative = 1;
                let carry: i32 = 1;
                let j: i32 = 0;
                while j < width {
                    let value: i32 = 0xffffff - result[j] + carry;
                    result[j] = value & 0xffffff;
                    carry = value >> 24;
                    j += 1;
                }
            }
            let used: i32 = width;
            while used > 0 {
                if result[used - 1] != 0 { break; }
                used -= 1;
            }
            if used == 0 { return fs_zero_bigint; }
            let digits: I32Array = result;
            if used != width {
                digits = [0; used];
                array_copy(I32Array, I32Array, digits, 0, result, 0, used);
            }
            return BigInt { negative: negative, digits: digits };
        }

        fn fs_bigint_not(value: BigInt) -> BigInt {
            let digits: I32Array = value.digits;
            if len!(digits) == 0 { return fs_negative_one_bigint; }
            let negative: BigInt = BigInt {
                negative: 1 - value.negative,
                digits: value.digits,
            };
            return fs_bigint_sub(negative, fs_one_bigint);
        }

        // BigInt shifts are magnitude shifts with arithmetic rounding for a
        // negative right operand. A huge right shift saturates to 0 or -1.
        // I32Array lengths and indices are represented as signed i32 throughout
        // the runtime, so no BigInt magnitude may exceed i32::MAX limbs. Check
        // the exact required length in i64 before allocating; larger results
        // produce RangeError instead of wrapping the array length negative.
        fn fs_bigint_shift(value: BigInt, shift: BigInt, left_shift: i32) -> BigInt {
            let value_digits: I32Array = value.digits;
            let value_len: i32 = len!(value_digits);
            if value_len == 0 { return fs_zero_bigint; }
            let shift_digits: I32Array = shift.digits;
            let shift_len: i32 = len!(shift_digits);
            let shift_left: i32 = left_shift ^ shift.negative;
            let count: i32 = 0;
            let too_large: i32 = 0;
            if shift_len == 1 { count = shift_digits[0]; }
            else if shift_len == 2 {
                if shift_digits[1] <= 127 {
                    count = shift_digits[1] * 0x1000000 + shift_digits[0];
                } else { too_large = 1; }
            } else if shift_len > 2 { too_large = 1; }
            if too_large != 0 {
                if shift_left != 0 {
                    throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt is too large")));
                }
                if value.negative != 0 { return fs_negative_one_bigint; }
                return fs_zero_bigint;
            }
            if count == 0 { return value; }
            let limb_shift: i32 = count / 24;
            let bit_shift: i32 = count % 24;
            if shift_left != 0 {
                let carry_limb: i32 = 0;
                if bit_shift != 0 {
                    if value_digits[value_len - 1] >= (1 << (24 - bit_shift)) {
                        carry_limb = 1;
                    }
                }
                let result_limbs: i64 = (value_len as i64) + (limb_shift as i64) + (carry_limb as i64);
                if result_limbs > 2147483647 {
                    throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt is too large")));
                }
                let capacity: i32 = result_limbs as i32;
                let result: I32Array = [0; capacity];
                let factor: i64 = (1 as i64) << (bit_shift as i64);
                let left_carry: i64 = 0;
                let i: i32 = 0;
                while i < value_len {
                    let shifted: i64 = (value_digits[i] as i64) * factor + left_carry;
                    result[i + limb_shift] = (shifted & 0xffffff) as i32;
                    left_carry = shifted >> 24;
                    i += 1;
                }
                if left_carry != 0 { result[value_len + limb_shift] = left_carry as i32; }
                let used: i32 = capacity;
                while used > 0 {
                    if result[used - 1] != 0 { break; }
                    used -= 1;
                }
                if used == 0 { return fs_zero_bigint; }
                let digits: I32Array = result;
                if used != capacity {
                    digits = [0; used];
                    array_copy(I32Array, I32Array, digits, 0, result, 0, used);
                }
                return BigInt { negative: value.negative, digits: digits };
            }
            if limb_shift >= value_len {
                if value.negative != 0 { return fs_negative_one_bigint; }
                return fs_zero_bigint;
            }
            let output_len: i32 = value_len - limb_shift;
            if output_len == 2147483647 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt is too large")));
            }
            let capacity: i32 = output_len + 1;
            let result: I32Array = [0; capacity];
            let right_carry: i32 = 0;
            let i: i32 = value_len - 1;
            while i >= limb_shift {
                let destination: i32 = i - limb_shift;
                if bit_shift == 0 { result[destination] = value_digits[i]; }
                else {
                    result[destination] = (value_digits[i] >> bit_shift) | (right_carry << (24 - bit_shift));
                    right_carry = value_digits[i] & ((1 << bit_shift) - 1);
                }
                i -= 1;
            }
            let discarded: i32 = 0;
            let j: i32 = 0;
            while j < limb_shift {
                if value_digits[j] != 0 { discarded = 1; break; }
                j += 1;
            }
            if bit_shift != 0 {
                if (value_digits[limb_shift] & ((1 << bit_shift) - 1)) != 0 { discarded = 1; }
            }
            if value.negative != 0 && discarded != 0 {
                let add_carry: i32 = 1;
                let k: i32 = 0;
                while k < output_len && add_carry != 0 {
                    let sum: i32 = result[k] + add_carry;
                    result[k] = sum & 0xffffff;
                    add_carry = sum >> 24;
                    k += 1;
                }
                if add_carry != 0 { result[output_len] = add_carry; }
            }
            let used: i32 = capacity;
            while used > 0 {
                if result[used - 1] != 0 { break; }
                used -= 1;
            }
            if used == 0 { return fs_zero_bigint; }
            let digits: I32Array = result;
            if used != capacity {
                digits = [0; used];
                array_copy(I32Array, I32Array, digits, 0, result, 0, used);
            }
            return BigInt { negative: value.negative, digits: digits };
        }

        fn fs_bitwise(left: anyref, right: anyref, operation: i32) -> anyref {
            left = ToNumeric(left);
            right = ToNumeric(right);
            if ref_test!(left, BigInt) && ref_test!(right, BigInt) {
                if operation <= 2 {
                    return fs_bigint_bitwise(left as BigInt, right as BigInt, operation);
                }
                if operation == 3 { return fs_bigint_shift(left as BigInt, right as BigInt, 1); }
                if operation == 4 { return fs_bigint_shift(left as BigInt, right as BigInt, 0); }
                let error: anyref = create_error(data!("TypeError"), create_string_from_array("BigInt unsigned right shift is not allowed"));
                throw!(JSException, error);
            }
            if ref_test!(left, Number) && ref_test!(right, Number) {
                let a: i32 = ToInt32(left);
                let b: i32 = ToInt32(right);
                let result: i32;
                if operation == 0 { result = a & b; }
                else if operation == 1 { result = a | b; }
                else if operation == 2 { result = a ^ b; }
                else if operation == 3 { result = a << (b & 31); }
                else if operation == 4 { result = a >> (b & 31); }
                else if operation == 5 {
                    let mask: i64 = ((1 as i64) << (32 as i64)) - (1 as i64);
                    let unsigned: i64 = (a as i64) & mask;
                    let count: i64 = (b & 31) as i64;
                    return new_number((unsigned >> count) as f64);
                }
                else { throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Invalid bitwise operation"))); }
                return new_number(result as f64);
            }
            let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot mix BigInt and other types"));
            throw!(JSException, error);
        }

        fn fs_bigint_sum_signed(left: BigInt, right: BigInt, right_negative: i32) -> BigInt {
            let a: I32Array = left.digits;
            let b: I32Array = right.digits;
            let a_len: i32 = len!(a);
            let b_len: i32 = len!(b);
            if b_len == 0 { return left; }
            if a_len == 0 {
                if right.negative == right_negative { return right; }
                return BigInt { negative: right_negative, digits: b };
            }
            if left.negative == right_negative {
                let length: i32 = a_len;
                if b_len > length { length = b_len; }
                let sum: I32Array = [0; length];
                let carry: i32 = 0;
                let i: i32 = 0;
                while i < length {
                    let value: i32 = carry;
                    if i < a_len { value += a[i]; }
                    if i < b_len { value += b[i]; }
                    sum[i] = value & 0xffffff;
                    carry = value >> 24;
                    i += 1;
                }
                if carry != 0 {
                    if length == 2147483647 {
                        throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt is too large")));
                    }
                    let expanded: I32Array = [0; length + 1];
                    array_copy(I32Array, I32Array, expanded, 0, sum, 0, length);
                    expanded[length] = carry;
                    sum = expanded;
                }
                return BigInt { negative: left.negative, digits: sum };
            }

            let order: i32 = 0;
            if a_len < b_len { order = -1; }
            else if a_len > b_len { order = 1; }
            else {
                let j: i32 = a_len;
                while j > 0 {
                    j -= 1;
                    if a[j] < b[j] { order = -1; break; }
                    if a[j] > b[j] { order = 1; break; }
                }
            }
            if order == 0 { return fs_zero_bigint; }
            let bigger: I32Array = a;
            let smaller: I32Array = b;
            let negative: i32 = left.negative;
            if order < 0 { bigger = b; smaller = a; negative = right_negative; }
            let big_len: i32 = len!(bigger);
            let small_len: i32 = len!(smaller);
            let result: I32Array = [0; big_len];
            let borrow: i32 = 0;
            let k: i32 = 0;
            while k < big_len {
                let value: i32 = bigger[k] - borrow;
                if k < small_len { value -= smaller[k]; }
                borrow = 0;
                if value < 0 { value += 0x1000000; borrow = 1; }
                result[k] = value;
                k += 1;
            }
            let used: i32 = big_len;
            while used > 0 {
                if result[used - 1] != 0 { break; }
                used -= 1;
            }
            if used == 0 { return fs_zero_bigint; }
            if used != big_len {
                let trimmed: I32Array = [0; used];
                array_copy(I32Array, I32Array, trimmed, 0, result, 0, used);
                result = trimmed;
            }
            return BigInt { negative: negative, digits: result };
        }

        fn fs_bigint_mul(left: BigInt, right: BigInt) -> BigInt {
            let a: I32Array = left.digits;
            let b: I32Array = right.digits;
            let a_len: i32 = len!(a);
            let b_len: i32 = len!(b);
            if a_len == 0 || b_len == 0 { return fs_zero_bigint; }
            let negative: i32 = left.negative ^ right.negative;
            // Multiplication by one can share the immutable magnitude.
            if a_len == 1 && a[0] == 1 {
                if negative == right.negative { return right; }
                return BigInt { negative: negative, digits: b };
            }
            if b_len == 1 && b[0] == 1 {
                if negative == left.negative { return left; }
                return BigInt { negative: negative, digits: a };
            }
            // Single-limb values avoid allocating a second array for trimming.
            if a_len == 1 && b_len == 1 {
                let product: i64 = (a[0] as i64) * (b[0] as i64);
                let high: i32 = (product >> (24 as i64)) as i32;
                if high == 0 {
                    let single: I32Array = [0; 1];
                    single[0] = product as i32;
                    return BigInt { negative: negative, digits: single };
                }
                let pair: I32Array = [0; 2];
                pair[0] = (product & (0xffffff as i64)) as i32;
                pair[1] = high;
                return BigInt { negative: negative, digits: pair };
            }
            let size: i64 = (a_len as i64) + (b_len as i64);
            if size > (2147483647 as i64) {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt is too large")));
            }
            let length: i32 = size as i32;
            let result: I32Array = [0; length];
            let i: i32 = 0;
            while i < a_len {
                let carry: i64 = 0;
                let j: i32 = 0;
                while j < b_len {
                    let position: i32 = i + j;
                    let product: i64 = (a[i] as i64) * (b[j] as i64) + (result[position] as i64) + carry;
                    result[position] = (product & (0xffffff as i64)) as i32;
                    carry = product >> (24 as i64);
                    j += 1;
                }
                result[i + b_len] = carry as i32;
                i += 1;
            }
            if result[length - 1] == 0 {
                let trimmed: I32Array = [0; length - 1];
                array_copy(I32Array, I32Array, trimmed, 0, result, 0, length - 1);
                result = trimmed;
            }
            return BigInt { negative: negative, digits: result };
        }

        // Exponentiation by squaring keeps the number of multiplications
        // logarithmic in the exponent. The fast cases avoid walking massive
        // exponents for 0 and +/-1. Other results use the existing checked
        // BigInt multiply, which rejects lengths outside the digit representation.
        fn fs_bigint_pow(base: BigInt, exponent: BigInt) -> BigInt {
            if exponent.negative != 0 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt negative exponent")));
            }
            let exponent_digits: I32Array = exponent.digits;
            let exponent_len: i32 = len!(exponent_digits);
            if exponent_len == 0 { return fs_one_bigint; }
            let base_digits: I32Array = base.digits;
            let base_len: i32 = len!(base_digits);
            if base_len == 0 { return fs_zero_bigint; }
            if base_len == 1 && base_digits[0] == 1 {
                if base.negative != 0 && (exponent_digits[0] & 1) != 0 {
                    return fs_negative_one_bigint;
                }
                return fs_one_bigint;
            }

            // For |base| >= 2, a result needs at least exponent + 1 bits.
            // Reject exponents that cannot fit the signed i32 limb length
            // before entering the squaring loop or allocating intermediate arrays.
            if exponent_len > 2 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt is too large")));
            }
            let exponent_value: i64 = exponent_digits[0] as i64;
            if exponent_len == 2 {
                exponent_value += (exponent_digits[1] as i64) * 0x1000000;
            }
            let max_bits: i64 = (2147483647 as i64) * 24;
            if exponent_value >= max_bits {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt is too large")));
            }

            let highest_bits: i32 = 0;
            let highest: i32 = exponent_digits[exponent_len - 1];
            while highest > 0 { highest_bits += 1; highest = highest >> 1; }
            let bit_count: i32 = (exponent_len - 1) * 24 + highest_bits;
            let result: BigInt = fs_one_bigint;
            let factor: BigInt = base;
            let bit: i32 = 0;
            while bit < bit_count {
                if (exponent_digits[bit / 24] & (1 << (bit % 24))) != 0 {
                    result = fs_bigint_mul(result, factor);
                }
                if bit + 1 < bit_count {
                    factor = fs_bigint_mul(factor, factor);
                }
                bit += 1;
            }
            return result;
        }

        // Restoring division over immutable base-2^24 operands. Scratch space
        // is proportional to the input sizes and allocated once per operation;
        // the inner loop never creates per-bit arrays or BigInt wrappers.
        fn fs_bigint_divmod(left: BigInt, right: BigInt, remainder_only: i32) -> BigInt {
            let dividend: I32Array = left.digits;
            let divisor: I32Array = right.digits;
            let dividend_len: i32 = len!(dividend);
            let original_dividend_len: i32 = dividend_len;
            let divisor_len: i32 = len!(divisor);
            while dividend_len > 0 {
                if dividend[dividend_len - 1] != 0 { break; }
                dividend_len -= 1;
            }
            while divisor_len > 0 {
                if divisor[divisor_len - 1] != 0 { break; }
                divisor_len -= 1;
            }
            if divisor_len == 0 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt division by zero")));
            }
            if dividend_len == 0 { return fs_zero_bigint; }
            if dividend_len != len!(dividend) {
                let normalized: I32Array = [0; dividend_len];
                array_copy(I32Array, I32Array, normalized, 0, dividend, 0, dividend_len);
                dividend = normalized;
            }
            if divisor_len == 1 && divisor[0] == 1 {
                if remainder_only != 0 { return fs_zero_bigint; }
                let negative: i32 = left.negative ^ right.negative;
                if negative == left.negative && original_dividend_len == dividend_len { return left; }
                return BigInt { negative: negative, digits: dividend };
            }
            let top: i32 = dividend_len - 1;
            while dividend[top] == 0 { top -= 1; }
            if top > 89478484 {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt is too large")));
            }
            let highest_bits: i32 = 0;
            let highest: i32 = dividend[top];
            while highest > 0 { highest_bits += 1; highest = highest >> 1; }
            let bit_count: i32 = top * 24 + highest_bits;
            if divisor_len > dividend_len {
                if remainder_only != 0 { return BigInt { negative: left.negative, digits: dividend }; }
                return fs_zero_bigint;
            }
            let quotient_capacity: i32 = dividend_len - divisor_len + 1;
            // Remainder never writes a quotient; reuse the canonical empty
            // digits instead of allocating even an empty scratch array.
            let quotient: I32Array = fs_zero_bigint.digits;
            if remainder_only == 0 { quotient = [0; quotient_capacity]; }
            let remainder_size: i64 = (divisor_len as i64) + 1;
            if remainder_size > (2147483647 as i64) {
                throw!(JSException, create_error(data!("RangeError"), create_string_from_array("BigInt is too large")));
            }
            let remainder: I32Array = [0; remainder_size as i32];
            let remainder_len: i32 = 0;
            let bit: i32 = bit_count;
            while bit > 0 {
                bit -= 1;
                let source_limb: i32 = bit / 24;
                let source_bit: i32 = bit % 24;
                let carry: i32 = (dividend[source_limb] >> source_bit) & 1;
                let i: i32 = 0;
                while i < remainder_len {
                    let shifted: i32 = (remainder[i] << 1) | carry;
                    remainder[i] = shifted & 0xffffff;
                    carry = shifted >> 24;
                    i += 1;
                }
                if carry != 0 || remainder_len == 0 {
                    remainder[remainder_len] = carry;
                    remainder_len += 1;
                }
                let order: i32 = 0;
                if remainder_len > divisor_len { order = 1; }
                else if remainder_len == divisor_len {
                    let j: i32 = divisor_len;
                    while j > 0 {
                        j -= 1;
                        if remainder[j] < divisor[j] { order = -1; break; }
                        if remainder[j] > divisor[j] { order = 1; break; }
                    }
                } else { order = -1; }
                if order >= 0 {
                    let borrow: i32 = 0;
                    let k: i32 = 0;
                    while k < divisor_len {
                        let value: i32 = remainder[k] - divisor[k] - borrow;
                        borrow = 0;
                        if value < 0 { remainder[k] = value + 0x1000000; borrow = 1; }
                        else { remainder[k] = value; }
                        k += 1;
                    }
                    if remainder_len > divisor_len {
                        remainder[divisor_len] = remainder[divisor_len] - borrow;
                    }
                    let used: i32 = remainder_len;
                    while used > 0 {
                        if remainder[used - 1] != 0 { break; }
                        used -= 1;
                    }
                    remainder_len = used;
                    if remainder_only == 0 {
                        let quotient_limb: i32 = bit / 24;
                        let quotient_bit: i32 = bit % 24;
                        quotient[quotient_limb] = quotient[quotient_limb] | (1 << quotient_bit);
                    }
                }
            }
            if remainder_only != 0 {
                if remainder_len == 0 { return fs_zero_bigint; }
                if remainder_len == 1 {
                    if remainder[0] == 0 { return fs_zero_bigint; }
                }
                let trimmed: I32Array = [0; remainder_len];
                array_copy(I32Array, I32Array, trimmed, 0, remainder, 0, remainder_len);
                return BigInt { negative: left.negative, digits: trimmed };
            }
            let quotient_len: i32 = quotient_capacity;
            while quotient_len > 0 {
                if quotient[quotient_len - 1] != 0 { break; }
                quotient_len -= 1;
            }
            if quotient_len == 0 { return fs_zero_bigint; }
            if quotient_len != quotient_capacity {
                let trimmed: I32Array = [0; quotient_len];
                array_copy(I32Array, I32Array, trimmed, 0, quotient, 0, quotient_len);
                quotient = trimmed;
            }
            return BigInt { negative: left.negative ^ right.negative, digits: quotient };
        }

        fn fs_bigint_div(left: BigInt, right: BigInt) -> BigInt {
            return fs_bigint_divmod(left, right, 0);
        }

        fn fs_bigint_rem(left: BigInt, right: BigInt) -> BigInt {
            return fs_bigint_divmod(left, right, 1);
        }

        fn add(arg1: anyref, arg2: anyref) -> anyref {
            if ref_test!(arg1, Number) && ref_test!(arg2, Number) {
                return new_number((arg1 as Number).value + (arg2 as Number).value);
            }
            let result: f64;

            arg1 = ToPrimitive(arg1, 0);
            arg2 = ToPrimitive(arg2, 0);

            if is_string(arg1) || is_string(arg2) {
                // Both ToPrimitive operations above still happen first and
                // in order. Converting other primitives retains left-to-right
                // error ordering; existing strings need no conversion.
                if !is_string(arg1) { arg1 = ToString(arg1); }
                if !is_string(arg2) { arg2 = ToString(arg2); }
                return fs_concat_string_values(arg1, arg2);
            }

            arg1 = ToNumeric(arg1);
            arg2 = ToNumeric(arg2);

            if ref_test!(arg1, Number) && ref_test!(arg2, Number) {
                result = (arg1 as Number).value + (arg2 as Number).value;
                return new_number(result);
            } else if ref_test!(arg1, BigInt) && ref_test!(arg2, BigInt) {
                return fs_bigint_add(arg1 as BigInt, arg2 as BigInt);
            }

            let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot mixed different types for addition, use explicit conversion"));
            throw!(JSException, error);
        }

        fn div(arg1: anyref, arg2: anyref) -> anyref {
            if ref_test!(arg1, Number) && ref_test!(arg2, Number) {
                return new_number((arg1 as Number).value / (arg2 as Number).value);
            }
            arg1 = ToNumeric(arg1);
            arg2 = ToNumeric(arg2);

            if ref_test!(arg1, Number) && ref_test!(arg2, Number) {
                let result: f64 = (arg1 as Number).value / (arg2 as Number).value;
                return new_number(result);
            } else if ref_test!(arg1, BigInt) && ref_test!(arg2, BigInt) {
                return fs_bigint_div(arg1 as BigInt, arg2 as BigInt);
            } else if ref_test!(arg1, BigInt) || ref_test!(arg2, BigInt) {
                let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot mixed different types for division, use explicit conversion"));
                throw!(JSException, error);
            }

            let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot mixed different types for division, use explicit conversion"));
            throw!(JSException, error);

        }

        fn sub(arg1: anyref, arg2: anyref) -> anyref {
            if ref_test!(arg1, Number) && ref_test!(arg2, Number) {
                return new_number((arg1 as Number).value - (arg2 as Number).value);
            }
            arg1 = ToNumeric(arg1);
            arg2 = ToNumeric(arg2);

            if ref_test!(arg1, Number) && ref_test!(arg2, Number) {
                let result: f64 = (arg1 as Number).value - (arg2 as Number).value;
                return new_number(result);
            } else if ref_test!(arg1, BigInt) && ref_test!(arg2, BigInt) {
                return fs_bigint_sub(arg1 as BigInt, arg2 as BigInt);
            }

            let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot mixed different types for subtraction, use explicit conversion"));
            throw!(JSException, error);
        }

        fn mul(arg1: anyref, arg2: anyref) -> anyref {
            if ref_test!(arg1, Number) && ref_test!(arg2, Number) {
                return new_number((arg1 as Number).value * (arg2 as Number).value);
            }
            arg1 = ToNumeric(arg1);
            arg2 = ToNumeric(arg2);

            if ref_test!(arg1, Number) && ref_test!(arg2, Number) {
                let result: f64 = (arg1 as Number).value * (arg2 as Number).value;
                return new_number(result);
            } else if ref_test!(arg1, BigInt) && ref_test!(arg2, BigInt) {
                return fs_bigint_mul(arg1 as BigInt, arg2 as BigInt);
            }

            let error: anyref = create_error(data!("TypeError"), create_string_from_array("Cannot mixed different types for multiplication, use explicit conversion"));
            throw!(JSException, error);
        }

        fn mod_op(arg1: anyref, arg2: anyref) -> anyref {
            arg1 = ToNumeric(arg1);
            arg2 = ToNumeric(arg2);
            if ref_test!(arg1, Number) && ref_test!(arg2, Number) {
                let dividend: f64 = (arg1 as Number).value;
                let divisor: f64 = (arg2 as Number).value;
                if dividend != dividend || divisor != divisor || divisor == 0.0 || dividend == f64::INFINITY || dividend == f64::NEG_INFINITY {
                    return new_number(f64::NAN);
                }
                if dividend == 0.0 || divisor == f64::INFINITY || divisor == f64::NEG_INFINITY {
                    return new_number(dividend);
                }
                let mut remaining: f64 = dividend;
                let mut step: f64 = divisor;
                if remaining < 0.0 { remaining = -remaining; }
                if step < 0.0 { step = -step; }
                let minimum_step: f64 = step;
                // Binary long division avoids an overflowing quotient and the
                // rounding/cancellation of x - trunc(x/y)*y. Every subtraction
                // is exact, including for subnormal operands.
                while step <= remaining / 2.0 {
                    step = step * 2.0;
                }
                while step >= minimum_step {
                    if remaining >= step { remaining = remaining - step; }
                    if step == minimum_step { break; }
                    step = step / 2.0;
                }
                if dividend < 0.0 { remaining = -remaining; }
                return new_number(remaining);
            }
            if ref_test!(arg1, BigInt) && ref_test!(arg2, BigInt) {
                return fs_bigint_rem(arg1 as BigInt, arg2 as BigInt);
            }
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot mixed different types for remainder, use explicit conversion")));
        }

        fn fs_exp_mixed_type_error() -> anyref {
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Cannot mix BigInt and other types")));
        }

        fn exp(arg1: anyref, arg2: anyref) -> anyref {
            throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Exponentiation is unavailable in standalone JAWSM")));
        }

        fn strict_not_equal(arg1: anyref, arg2: anyref) -> i31ref {
            return !strict_equal(arg1, arg2);
        }

        fn loose_not_equal(arg1: anyref, arg2: anyref) -> i31ref {
            return !loose_equal(arg1, arg2);
        }

        fn operator_in(arg1: anyref, arg2: anyref) -> i31ref {
            if !is_object(arg2) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Property membership requires an object")));
            }
            // The common numeric dense-index case has no observable key
            // conversion. Misses still follow descriptors and prototypes.
            if ref_test!(arg1, Number) {
                let number: f64 = (arg1 as Number).value;
                if number >= 0.0 && number < 2147483647.0 && number == floor!(number) {
                    if ref_test!(arg2, Array) {
                        if is_array_element_available(arg2 as Array, number as i32) { return 1 as i31ref; }
                    } else if fs_is_uint8array(arg2) {
                        return fs_uint8array_valid_index(fs_uint8array_record(arg2), number as i64) as i31ref;
                    }
                }
            }
            let key: anyref = ToPropertyKey(arg1);
            return fs_has_property_key(arg2, key) as i31ref;
        }

        fn bind_this(function: Function, this: anyref) -> Function {
            function.this = this;
            // Arrows use their creation-time receiver for every call. Keep the
            // marker in an unused Function.builtin bit so arrow creation does
            // not allocate a property map or enlarge every Function object.
            function.builtin = function.builtin | (1 << 31);
            return function;
        }

        fn strict_equal(arg1: anyref, arg2: anyref) -> i31ref {
            let mut i: i32 = 0;
            let mut len: i32 = 0;
            let str1: String;
            let str2: String;
            let static_str1: StaticString;
            let static_str2: StaticString;
            let char_array1: I32Array;
            let char_array2: I32Array;
            let offset: i32;
            let result: i32;

            if ref_test!(arg1, null) && ref_test!(arg2, null) {
                return 1 as i31ref;
            }

            if ref_test!(arg1, Symbol) || ref_test!(arg2, Symbol) {
                if ref_test!(arg1, Symbol) && ref_test!(arg2, Symbol) {
                    return (arg1 as Symbol == arg2 as Symbol) as i31ref;
                }
                return 0 as i31ref;
            }

            if ref_test!(arg1, null) || ref_test!(arg2, null) {
                return 0 as i31ref;
            }

            if ref_test!(arg1, Number) && ref_test!(arg2, Number) {
                let num1: Number = arg1 as Number;
                let num2: Number = arg2 as Number;
                return (num1.value == num2.value) as i31ref;
            }

            // BigInt is a primitive value; separately allocated boxes with the
            // same canonical sign and limbs compare equal.
            if ref_test!(arg1, BigInt) && ref_test!(arg2, BigInt) {
                let first: BigInt = arg1 as BigInt;
                let second: BigInt = arg2 as BigInt;
                if first.negative != second.negative { return 0 as i31ref; }
                let first_digits: I32Array = first.digits;
                let second_digits: I32Array = second.digits;
                let count: i32 = len!(first_digits);
                if count != len!(second_digits) { return 0 as i31ref; }
                let digit: i32 = 0;
                while digit < count {
                    if first_digits[digit] != second_digits[digit] { return 0 as i31ref; }
                    digit += 1;
                }
                return 1 as i31ref;
            }

            if ref_test!(arg1, i31ref) && ref_test!(arg2, i31ref) {
                return ((arg1 as i31ref) == (arg2 as i31ref)) as i31ref;
            }

            if ref_test!(arg1, String) && ref_test!(arg2, String) {
                str1 = arg1 as String;
                str2 = arg2 as String;

                if str1.length != str2.length {
                    return 0 as i31ref;
                }
                len = str1.length;
                char_array1 = str1.data;
                char_array2 = str2.data;
                while i < len {
                    if char_array1[i] != char_array2[i] {
                        return 0 as i31ref;
                    }
                    i += 1;
                }

                return 1 as i31ref;
            }

            if ref_test!(arg1, StaticString) && ref_test!(arg2, StaticString) {
                static_str1 = arg1 as StaticString;
                static_str2 = arg2 as StaticString;
                if static_str1.length != static_str2.length { return 0 as i31ref; }
                if static_str1.offset == static_str2.offset { return 1 as i31ref; }
                len = static_str1.length;
                while i < len {
                    if memory::<u16>[static_str1.offset + i * 2] != memory::<u16>[static_str2.offset + i * 2] {
                        return 0 as i31ref;
                    }
                    i += 1;
                }
                return 1 as i31ref;
            }

            if ref_test!(arg1, String) && ref_test!(arg2, StaticString) {
                str1 = arg1 as String;
                static_str2 = arg2 as StaticString;

                return compare_string_and_static_string(str1, static_str2) as i31ref;
            }

            if ref_test!(arg1, StaticString) && ref_test!(arg2, String) {
                static_str1 = arg1 as StaticString;
                str2 = arg2 as String;

                if static_str1.length != str2.length {
                    return 0 as i31ref;
                }
                len = static_str1.length;
                offset = static_str1.offset;
                char_array2 = str2.data;
                while i < len {
                    if memory::<u16>[offset + (i * 2)] != char_array2[i] {
                        return 0 as i31ref;
                    }
                    i += 1;
                }

                return 1 as i31ref;
            }

            if ref_test!(arg1, Function) && ref_test!(arg2, Function) {
                result = arg1 as Function == arg2 as Function;
                return result as i31ref;
            }

            if ref_test!(arg1, Object) && ref_test!(arg2, Object) {
                return (arg1 as Object == arg2 as Object) as i31ref;
            }
            if ref_test!(arg1, ArgumentsObject) && ref_test!(arg2, ArgumentsObject) {
                return (arg1 as ArgumentsObject == arg2 as ArgumentsObject) as i31ref;
            }
            if ref_test!(arg1, Array) && ref_test!(arg2, Array) {
                return (arg1 as Array == arg2 as Array) as i31ref;
            }
            if ref_test!(arg1, GlobalThis) && ref_test!(arg2, GlobalThis) {
                return (arg1 as GlobalThis == arg2 as GlobalThis) as i31ref;
            }
            if ref_test!(arg1, Promise) && ref_test!(arg2, Promise) {
                return (arg1 as Promise == arg2 as Promise) as i31ref;
            }
            if ref_test!(arg1, Generator) && ref_test!(arg2, Generator) {
                return (arg1 as Generator == arg2 as Generator) as i31ref;
            }
            if ref_test!(arg1, AsyncGenerator) && ref_test!(arg2, AsyncGenerator) {
                return (arg1 as AsyncGenerator == arg2 as AsyncGenerator) as i31ref;
            }

            return 0 as i31ref;
        }

        fn compare_string_range_and_static_string(str: String, start: i32, end: i32, static_str: StaticString) -> i32 {
            let char_array: I32Array;
            let len: i32;
            let static_str_len: i32 = static_str.length;
            let offset: i32;
            let mut i: i32;
            len = end - start;

            if len != static_str.length {
                return 0;
            }
            offset = static_str.offset;
            char_array = str.data;
            while i <= end {
                if char_array[i] != memory::<u16>[offset + (i * 2)] {
                    return 0;
                }
                i += 1;
            }

            return 1;
        }

        fn compare_string_and_static_string(str: String, static_str: StaticString) -> i32 {
            let char_array: I32Array;
            let len: i32;
            let offset: i32;
            let mut i: i32;

            if str.length != static_str.length {
                return 0;
            }
            len = str.length;
            offset = static_str.offset;
            char_array = str.data;
            while i < len {
                if char_array[i] != memory::<u16>[offset + (i * 2)] {
                    return 0;
                }
                i += 1;
            }

            return 1;
        }

        fn is_a_string(arg: anyref) -> i32 {
            return ref_test!(arg, String) || ref_test!(arg, StaticString);
        }

        fn is_empty(arg: anyref) -> i32 {
            if !ref_test!(arg, null) && ref_test!(arg, i31ref) {
                return (arg as i31ref == 3);
            }

            return 0;
        }

        fn is_null(arg: anyref) -> i32 {
            if ref_test!(arg, null) { return 0; }
            if ref_test!(arg, i31ref) {
                return (arg as i31ref == 2);
            }

            return 0;
        }

        fn is_boolean(value: anyref) -> i32 {
            if ref_test!(value, null) {
                return 0;
            }

            if ref_test!(value, i31ref) {
                return (value as i31ref) == 0 || (value as i31ref) == 1;
            }
            return 0;
        }

        fn is_true(arg: anyref) -> i32 {
            if ref_test!(arg, null) {
                return 0;
            }

            if ref_test!(arg, i31ref) {
                return (arg as i31ref == 1);
            }

            return 0;
        }

        fn is_false(arg: anyref) -> i32 {
            if ref_test!(arg, null) {
                return 0;
            }

            if ref_test!(arg, i31ref) {
                return (arg as i31ref == 0);
            }

            return 0;
        }

        fn is_null_or_undefined(arg: anyref) -> i32 {
            if ref_test!(arg, null) {
                return 1;
            }

            if ref_test!(arg, i31ref) {
                return (arg as i31ref == 2);
            }

            return 0;
        }

        fn not_use_equal(arg1: anyref, arg2: anyref) -> i31ref {
            return !loose_equal(arg1, arg2);
        }

        fn loose_equal(arg1: anyref, arg2: anyref) -> i31ref {
            // Null and undefined compare loosely only with each other.
            // This path performs no object/primitive conversion hooks.
            if is_null_or_undefined(arg1) {
                return is_null_or_undefined(arg2) as i31ref;
            }
            if is_null_or_undefined(arg2) { return 0 as i31ref; }
            if (is_a_string(arg1) && is_a_string(arg2)) ||
               (ref_test!(arg1, Symbol) && ref_test!(arg2, Symbol)) ||
               (ref_test!(arg1, BigInt) && ref_test!(arg2, BigInt)) ||
               (!is_primitive(arg1) && !is_primitive(arg2)) ||
               (ref_test!(arg1, Number) && ref_test!(arg2, Number)) {
                return strict_equal(arg1, arg2);
            }

            if ref_test!(arg1, Number) && is_a_string(arg2) {
                return loose_equal(arg1, ToNumber(arg2));
            }

            if is_a_string(arg1) && ref_test!(arg2, Number) {
                return loose_equal(ToNumber(arg1), arg2);
            }

            // BigInt/Number equality must compare the exact mathematical
            // values. Comparing after conversion to f64 would incorrectly
            // equate distinct integers above 2^53 and round large BigInts.
            if ref_test!(arg1, BigInt) && ref_test!(arg2, Number) {
                return (fs_bigint_compare_number(arg1 as BigInt, arg2 as Number) == 0) as i31ref;
            }
            if ref_test!(arg1, Number) && ref_test!(arg2, BigInt) {
                return (fs_bigint_compare_number(arg2 as BigInt, arg1 as Number) == 0) as i31ref;
            }

            // StringToBigInt returns failure rather than throwing here.
            // Empty and whitespace-only strings parse as 0n; malformed
            // numeric text compares false.
            if ref_test!(arg1, BigInt) && is_a_string(arg2) {
                let parsed: Nullable<BigInt> = fs_try_string_to_bigint(arg2);
                if ref_test!(parsed, null) { return 0 as i31ref; }
                return strict_equal(arg1, parsed as BigInt);
            }
            if is_a_string(arg1) && ref_test!(arg2, BigInt) {
                let parsed: Nullable<BigInt> = fs_try_string_to_bigint(arg1);
                if ref_test!(parsed, null) { return 0 as i31ref; }
                return strict_equal(parsed as BigInt, arg2);
            }

            if is_boolean(arg1) {
                return loose_equal(ToNumber(arg1), arg2);
            }

            if is_boolean(arg2) {
                return loose_equal(arg1, ToNumber(arg2));
            }

            if (is_a_string(arg1) || ref_test!(arg1, Number) || ref_test!(arg1, Symbol) || ref_test!(arg1, BigInt)) && !is_primitive(arg2) {
                return loose_equal(arg1, ToPrimitive(arg2, 0));
            }

            if !is_primitive(arg1) && (is_a_string(arg2) || ref_test!(arg2, Number) || ref_test!(arg2, Symbol) || ref_test!(arg2, BigInt)) {
                return loose_equal(ToPrimitive(arg1, 0), arg2);
            }

            // TODO handle numbers + bigints

            return 0 as i31ref;
        }

        // Object identity is checked explicitly for all supported object
        // representations. No property lookup, allocation or JS hook runs
        // during the cycle check.
        fn fs_same_prototype_object(first: anyref, second: anyref) -> i32 {
            if is_null_or_undefined(first) && is_null_or_undefined(second) { return 1; }
            if ref_test!(first, Object) && ref_test!(second, Object) { return (first as Object) == (second as Object); }
            if ref_test!(first, Array) && ref_test!(second, Array) { return (first as Array) == (second as Array); }
            if ref_test!(first, Function) && ref_test!(second, Function) { return (first as Function) == (second as Function); }
            if ref_test!(first, ArgumentsObject) && ref_test!(second, ArgumentsObject) { return (first as ArgumentsObject) == (second as ArgumentsObject); }
            if ref_test!(first, GlobalThis) && ref_test!(second, GlobalThis) { return (first as GlobalThis) == (second as GlobalThis); }
            if ref_test!(first, Promise) && ref_test!(second, Promise) { return (first as Promise) == (second as Promise); }
            if ref_test!(first, Generator) && ref_test!(second, Generator) { return (first as Generator) == (second as Generator); }
            if ref_test!(first, AsyncGenerator) && ref_test!(second, AsyncGenerator) { return (first as AsyncGenerator) == (second as AsyncGenerator); }
            return 0;
        }
        fn fs_set_prototype_checked(target: anyref, prototype: anyref) -> i32 {
            let previous: anyref = get_own_prototype(target);
            if fs_same_prototype_object(previous, prototype) { return 1; }
            if !fs_is_extensible(target) { return 0; }
            // %Object.prototype% is the one supported immutable-prototype exotic.
            if ref_test!(target, Object) {
                if (target as Object) == (global_object_prototype as Object) { return 0; }
            }
            let current: anyref = prototype;
            while is_object(current) {
                if fs_same_prototype_object(current, target) { return 0; }
                current = get_own_prototype(current);
            }
            if ref_test!(target, Object) && !ref_test!(global_array_prototype, null) {
                if (target as Object) == (global_array_prototype as Object) { fs_array_indexed_prototype_clean = 0; }
            }
            if is_null(prototype) { set_own_prototype(target, null); }
            else { set_own_prototype(target, prototype); }
            return 1;
        }

        fn set_own_prototype(target: anyref, prototype: anyref) {
             if ref_test!(target, Object) {
                return (target as Object).own_prototype = prototype;
            } else if ref_test!(target, ArgumentsObject) {
                return (target as ArgumentsObject).own_prototype = prototype;
            } else if ref_test!(target, Function) {
                return (target as Function).own_prototype = prototype;
            } else if ref_test!(target, Promise) {
                return (target as Promise).own_prototype = prototype;
            } else if ref_test!(target, Generator) {
                return (target as Generator).own_prototype = prototype;
            } else if ref_test!(target, AsyncGenerator) {
                return (target as AsyncGenerator).own_prototype = prototype;
            } else if ref_test!(target, Array) {
                return (target as Array).own_prototype = prototype;
            } else if ref_test!(target, GlobalThis) {
                return (target as GlobalThis).own_prototype = prototype;
            }
        }

        fn get_own_prototype(target: anyref) -> anyref {
             if is_boolean(target) { return global_boolean_prototype; }
             if ref_test!(target, Object) {
                return (target as Object).own_prototype;
            } else if ref_test!(target, ArgumentsObject) {
                return (target as ArgumentsObject).own_prototype;
            } else if ref_test!(target, Function) {
                return (target as Function).own_prototype;
            } else if ref_test!(target, Promise) {
                return (target as Promise).own_prototype;
            } else if ref_test!(target, Generator) {
                return (target as Generator).own_prototype;
            } else if ref_test!(target, AsyncGenerator) {
                return (target as AsyncGenerator).own_prototype;
            } else if ref_test!(target, Array) {
                return (target as Array).own_prototype;
            } else if ref_test!(target, GlobalThis) {
                return (target as GlobalThis).own_prototype;
            } else if ref_test!(target, Number) {
                return global_number_prototype;
            } else if ref_test!(target, BigInt) {
                return global_bigint_prototype;
            } else if ref_test!(target, Symbol) {
                return global_symbol_prototype;
            } else if ref_test!(target, String) {
                return global_string_prototype;
            } else if ref_test!(target, StaticString) {
                return global_string_prototype;
            }

            return null;
        }

        fn instance_of(instance: anyref, constructor: anyref) -> i31ref {
            if !is_object(constructor) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Right-hand side of 'instanceof' is not an object")));
            }

            // GetMethod(C, @@hasInstance) is observable, even when ordinary
            // prototype-chain testing will be used below. In particular, a
            // user supplied method can implement `instanceof` for non-function
            // objects and a non-callable method must throw.
            let has_instance: anyref = get_property_value_sym(constructor, symbol_has_instance as Symbol);
            if !is_null_or_undefined(has_instance) {
                if !ref_test!(has_instance, Function) {
                    throw!(JSException, create_error(data!("TypeError"), create_string_from_array("@@hasInstance must be callable")));
                }
                let method: Function = has_instance as Function;
                // The common intrinsic path still performs the observable
                // GetMethod above, but avoids creating a one-element argument
                // buffer and entering a generic builtin call frame.
                if method == fs_function_has_instance as Function {
                    return fs_ordinary_has_instance(instance, constructor);
                }
                let result: anyref = fs_call_explicit(method, constructor, create_arguments_1(instance), null);
                return ToBoolean(result);
            }

            if !ref_test!(constructor, Function) {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Right-hand side of 'instanceof' is not callable")));
            }
            return fs_ordinary_has_instance(instance, constructor);
        }

        fn fs_ordinary_has_instance(instance: anyref, constructor: anyref) -> i31ref {
            if !ref_test!(constructor, Function) { return 0 as i31ref; }

            // Bound functions delegate [[HasInstance]] through the
            // InstanceofOperator, so the target's custom @@hasInstance hook
            // and its receiver are observable. Unwrapping only to read the
            // target's .prototype would skip both.
            let function: Function = constructor as Function;
            if function.builtin & 16 != 0 {
                let entries: EntriesArray = function.scope.entries;
                let bound: BoundFunctionRecord = entries[0] as BoundFunctionRecord;
                return instance_of(instance, bound.target);
            }

            if !is_object(instance) { return 0 as i31ref; }

            let target_prototype_anyref: anyref = fs_constructor_prototype(constructor as Function);
            // is it possible to define a local of ref type and not assign anything right away?
            let mut target_prototype: anyref = null;
            let mut prototype: anyref = null;

            // Every ECMAScript object can be a constructor's `.prototype`,
            // including Function.prototype itself, which is represented by a
            // Function rather than the ordinary Object record.
            if is_object(target_prototype_anyref) {
                target_prototype = target_prototype_anyref;
            } else {
                throw!(JSException, create_error(data!("TypeError"), create_string_from_array("Function has non-object prototype in instanceof check")));
            }

            prototype = get_own_prototype(instance);

            while !ref_test!(prototype, null) {
                if is_true(strict_equal(prototype, target_prototype)) {
                    return 1 as i31ref;
                }

                prototype = get_own_prototype(prototype);
            }
            return 0 as i31ref;
        }

        fn logical_or(arg1: anyref, arg2: anyref) -> anyref {
            let bool1: i31ref = ToBoolean(arg1);
            let bool2: i31ref = ToBoolean(arg2);

            if is_false(bool1) {
                return arg2;
            }

            if is_false(bool2) {
                return arg1;
            }

            return arg1;
        }

        fn logical_and(arg1: anyref, arg2: anyref) -> anyref {
            let bool1: i31ref = ToBoolean(arg1);
            let bool2: i31ref = ToBoolean(arg2);

            if is_false(bool1) {
                return arg1;
            }

            if is_false(bool2) {
                return arg2;
            }

            return arg2;
        }

        fn logical_not(arg: anyref) -> i31ref {
            let bool: i31ref = ToBoolean(arg);

            if is_true(bool) {
                return 0 as i31ref;
            }

            return 1 as i31ref;
        }

        fn type_of(arg: anyref) -> StaticString {
            if ref_test!(arg, null) {
                return new_static_string(data!("undefined"), 9);
            }

            if ref_test!(arg, i31ref) {
                let val: i32 = arg as i31ref as i32;
                if val == 0 || val == 1 {
                    return new_static_string(data!("boolean"), 7);
                }
                if val == 2 {
                    return new_static_string(data!("object"), 6);
                }
                return new_static_string(data!("undefined"), 9);
            }

            if ref_test!(arg, Number) {
                return new_static_string(data!("number"), 6);
            }

            if ref_test!(arg, Object) || ref_test!(arg, ArgumentsObject) || ref_test!(arg, Promise) || ref_test!(arg, Array) || ref_test!(arg, Generator) || ref_test!(arg, AsyncGenerator) {
                return new_static_string(data!("object"), 6);
            }

            if ref_test!(arg, StaticString) || ref_test!(arg, String) {
                return new_static_string(data!("string"), 6);
            }

            if ref_test!(arg, BigInt) {
                return new_static_string(data!("bigint"), 6);
            }
            if ref_test!(arg, Symbol) {
                return new_static_string(data!("symbol"), 6);
            }

            if ref_test!(arg, Function) {
                return new_static_string(data!("function"), 8);
            }

            return new_static_string(data!("undefined"), 9);
        }

        fn IsStringPrefix(prefix: String, str: String) -> i32 {
            let prefix_len: i32 = prefix.length as i32;
            let str_len: i32 = str.length as i32;
            let prefix_data: I32Array = prefix.data;
            let str_data: I32Array = str.data;

            if prefix_len > str_len {
                return 0;
            }

            let i: i32 = 0;
            while i < prefix_len {
                if prefix_data[i] != str_data[i] {
                    return 0;
                }
                i += 1;
            }

            return 1;
        }

        // https://262.ecma-international.org/13.0/#sec-islessthan
        fn IsLessThan(x: anyref, y: anyref, left_first: i32) -> i32 {
            if ref_test!(x, Number) && ref_test!(y, Number) {
                return Number_lessThan(x as Number, y as Number);
            }
            let mut px: anyref;
            let mut py: anyref;
            // These are assigned only on the string-comparison branch. Empty
            // placeholder strings/arrays used to allocate on every comparison.
            let mut strx: String;
            let mut stry: String;
            let mut strx_data: I32Array;
            let mut stry_data: I32Array;
            let mut i: i32;
            let mut stop: i32;
            let mut bi: Nullable<BigInt>;
            let mut nx: anyref;
            let mut ny: anyref;

            if left_first {
                px = ToPrimitive(x, TO_PRIMITIVE_NUMBER);
                py = ToPrimitive(y, TO_PRIMITIVE_NUMBER);
            } else {
                py = ToPrimitive(y, TO_PRIMITIVE_NUMBER);
                px = ToPrimitive(x, TO_PRIMITIVE_NUMBER);
            }

            if is_string(px) && is_string(py) {
                strx = ToString(px);
                stry = ToString(py);
                if IsStringPrefix(stry, strx) {
                    return 0;
                }
                if IsStringPrefix(strx, stry) {
                    return 1;
                }
                strx_data = strx.data;
                stry_data = stry.data;
                i = 0;
                stop = min_i32(strx.length, stry.length);
                while i < stop {
                    if strx_data[i] != stry_data[i] {
                        return strx_data[i] < stry_data[i];
                    }
                    i += 1;
                }
                throw!(JSException, create_string_from_array("IsLessThan string comparison: this point should be unreachable"));
            }

            if ref_test!(px, BigInt) && is_string(py) {
                bi = fs_try_string_to_bigint(py);
                if ref_test!(bi, null) {
                    return -1;
                }
                return fs_bigint_compare_bigint(px as BigInt, bi as BigInt) < 0;
            }

            if is_string(px) && ref_test!(py, BigInt) {
                bi = fs_try_string_to_bigint(px);
                if ref_test!(bi, null) {
                    return -1;
                }
                return fs_bigint_compare_bigint(bi as BigInt, py as BigInt) < 0;
            }

            nx = ToNumeric(px);
            ny = ToNumeric(py);

            if ref_test!(nx, Number) && ref_test!(ny, Number) {
                return Number_lessThan(nx as Number, ny as Number);
            }
            if ref_test!(nx, BigInt) && ref_test!(ny, BigInt) {
                return fs_bigint_compare_bigint(nx as BigInt, ny as BigInt) < 0;
            }

            if ref_test!(nx, BigInt) && ref_test!(ny, Number) {
                let order: i32 = fs_bigint_compare_number(nx as BigInt, ny as Number);
                if order == -2 { return -1; }
                return order < 0;
            }
            if ref_test!(nx, Number) && ref_test!(ny, BigInt) {
                let reverse_order: i32 = fs_bigint_compare_number(ny as BigInt, nx as Number);
                if reverse_order == -2 { return -1; }
                return reverse_order > 0;
            }

            throw!(JSException, create_string_from_array("not implemented: comparing bigints and numbers"));
        }

        // Compare canonical immutable little-endian base-2^24 magnitudes
        // directly. The helper allocates nothing and never narrows either
        // operand through Number.
        fn fs_bigint_compare_bigint(left: BigInt, right: BigInt) -> i32 {
            let left_digits: I32Array = left.digits;
            let right_digits: I32Array = right.digits;
            let left_length: i32 = len!(left_digits);
            let right_length: i32 = len!(right_digits);
            let left_negative: i32 = left.negative != 0 && left_length != 0;
            let right_negative: i32 = right.negative != 0 && right_length != 0;
            if left_negative != right_negative {
                if left_negative { return -1; }
                return 1;
            }

            let magnitude_order: i32 = 0;
            if left_length < right_length { magnitude_order = -1; }
            else if left_length > right_length { magnitude_order = 1; }
            else {
                let index: i32 = left_length;
                while index > 0 {
                    index -= 1;
                    let left_limb: i32 = left_digits[index];
                    let right_limb: i32 = right_digits[index];
                    if left_limb < right_limb { magnitude_order = -1; break; }
                    if left_limb > right_limb { magnitude_order = 1; break; }
                }
            }
            if left_negative { return -magnitude_order; }
            return magnitude_order;
        }

        // Compare the mathematical values, without rounding the BigInt to f64.
        // Return -1, 0 or 1, or -2 for an unordered NaN comparison. Each
        // finite f64 has at most 43 base-2^24 limbs; no scratch arrays or
        // Number/BigInt boxes are allocated on this path.
        fn fs_bigint_compare_number(bigint: BigInt, number: Number) -> i32 {
            let value: f64 = number.value;
            if value != value { return -2; }
            if value == f64::INFINITY { return -1; }
            if value == f64::NEG_INFINITY { return 1; }

            let limbs: I32Array = bigint.digits;
            let length: i32 = len!(limbs);
            let negative_bigint: i32 = bigint.negative != 0 && length != 0;
            let negative_number: i32 = value < 0.0;
            if negative_bigint != negative_number {
                if negative_bigint { return -1; }
                return 1;
            }
            // A canonical 44-limb magnitude exceeds every finite f64.
            if length > 43 {
                if negative_bigint { return -1; }
                return 1;
            }
            let magnitude: f64 = value;
            if negative_number { magnitude = -value; }
            let integral: f64 = trunc!(magnitude);
            let fractional: i32 = integral != magnitude;
            let order: i32 = 0;
            let index: i32 = 0;
            while integral >= 1.0 {
                let quotient: f64 = integral / 16777216.0;
                quotient = trunc!(quotient);
                let number_limb: i32 = (integral - quotient * 16777216.0) as i32;
                let bigint_limb: i32 = 0;
                if index < length { bigint_limb = limbs[index]; }
                // Higher limbs are visited later, and therefore dominate.
                if bigint_limb < number_limb { order = -1; }
                else if bigint_limb > number_limb { order = 1; }
                integral = quotient;
                index += 1;
            }
            while index < length {
                if limbs[index] != 0 { order = 1; }
                index += 1;
            }
            if order == 0 && fractional { order = -1; }
            if negative_bigint { return -order; }
            return order;
        }

        fn Number_lessThan(x: Number, y: Number) -> i32 {
            // Internal three-way result: -1 is unordered (the spec's undefined).
            // Negating false would incorrectly make NaN <= x and NaN >= x true.
            if is_nan(x) || is_nan(y) {
                return -1;
            }

            if x.value == f64::INFINITY {
                return 0;
            }

            if y.value == f64::INFINITY {
                return 1;
            }

            if y.value == f64::NEG_INFINITY {
                return 0;
            }

            if x.value == f64::NEG_INFINITY {
                return 1;
            }

            return x.value < y.value;
        }

        fn less_than_or_equal(arg1: anyref, arg2: anyref) -> i31ref {
            let result: i32 = IsLessThan(arg2, arg1, 0) == 0;
            return result as i31ref;
        }

        fn less_than(arg1: anyref, arg2: anyref) -> i31ref {
            let result: i32 = IsLessThan(arg1, arg2, 1) == 1;
            return result as i31ref;
        }

        fn greater_than(arg1: anyref, arg2: anyref) -> i31ref {
            let result: i32 = IsLessThan(arg2, arg1, 0) == 1;
            return result as i31ref;
        }

        fn greater_than_or_equal(arg1: anyref, arg2: anyref) -> i31ref {
            let result: i32 = IsLessThan(arg1, arg2, 1) == 0;
            return result as i31ref;
        }

        fn increment_number(arg1: anyref) -> anyref {
            if ref_test!(arg1, Number) {
                let num: Number = arg1 as Number;
                let result: f64 = num.value + 1.0;
                return new_number(result);
            }
            let numeric: anyref = ToNumeric(arg1);
            if ref_test!(numeric, BigInt) { return fs_bigint_add(numeric as BigInt, fs_one_bigint); }
            return new_number((numeric as Number).value + 1.0);
        }

        fn decrement_number(arg1: anyref) -> anyref {
            if ref_test!(arg1, Number) {
                let num: Number = arg1 as Number;
                let result: f64 = num.value - 1.0;
                return new_number(result);
            }
            let numeric: anyref = ToNumeric(arg1);
            if ref_test!(numeric, BigInt) { return fs_bigint_add(numeric as BigInt, fs_negative_one_bigint); }
            return new_number((numeric as Number).value - 1.0);
        }

        // Function to convert little-endian UTF-16 to UTF-8
        // Parameters:
        //   $src_offset: pointer to UTF-16 encoded string (little-endian)
        //   $src_length: length of UTF-16 string in bytes
        //   $dst_offset: pointer to output buffer for UTF-8 string
        // Returns:
        //   Length of the resulting UTF-8 string in bytes
        fn utf16le_to_utf8(src_offset: i32, src_length: i32, dst_offset: i32) -> i32 {
            let mut i: i32 = 0;
            let mut j: i32 = 0;
            let mut code_unit: i32;
            let mut code_point: i32;
            let mut high_surrogate: i32;

            while i < src_length {
                // load current code unit
                code_unit = memory::<u16>[src_offset + i];
                i = i + 2;
                if code_unit >= 0xD800 && code_unit <= 0xDBFF {
                    // code unit is a high surrogate
                    high_surrogate = code_unit;
                    code_unit = memory::<u16>[src_offset + i];
                    i = i + 2;

                    code_point = ((high_surrogate - 0xD800) << 10) + (code_unit - 0xDC00) + 0x10000;
                } else {
                    code_point = code_unit;
                }

                if code_point < 0x80 {
                    // 1 byte: 0xxxxxxx
                    memory::<i8>[dst_offset + j] = code_point;
                    j += 1;
                } else if code_point < 0x800 {
                    // 2 bytes: 110xxxxx 10xxxxxx
                    memory::<i8>[dst_offset + j] = 0xC0 | (code_point >> 6);
                    memory::<i8>[dst_offset + j + 1] = 0x80 | (code_point & 0x3F);
                    j += 2;
                } else if code_point < 0x10000 {
                    // 3 bytes: 1110xxxx 10xxxxxx 10xxxxxx
                    memory::<i8>[dst_offset + j] = 0xE0 | (code_point >> 12);
                    memory::<i8>[dst_offset + j + 1] = 0x80 | ((code_point >> 6) & 0x3F);
                    memory::<i8>[dst_offset + j + 2] = 0x80 | (code_point & 0x3F);
                    j += 3;
                } else {
                    // 4 bytes: 11110xxx 10xxxxxx 10xxxxxx 10xxxxxx
                    memory::<i8>[dst_offset + j] = 0xF0 | (code_point >> 18);
                    memory::<i8>[dst_offset + j + 1] = 0x80 | ((code_point >> 12) & 0x3F);
                    memory::<i8>[dst_offset + j + 2] = 0x80 | ((code_point >> 6) & 0x3F);
                    memory::<i8>[dst_offset + j + 3] = 0x80 | (code_point & 0x3F);
                    j += 4;
                }
            }

            return j;
        }

        fn writeF64AsAscii(value: f64, offset: i32) -> i32 {
            let mut current_offset: i32 = offset;
            let mut remaining_value: f64 = value;
            let divisor: f64 = 10.0;

            if value == f64::INFINITY {
                memory[offset] = 'I';
                memory[offset + 1] = 'n';
                memory[offset + 2] = 'f';
                memory[offset + 3] = 'i';
                memory[offset + 4] = 'n';
                memory[offset + 5] = 'i';
                memory[offset + 6] = 't';
                memory[offset + 7] = 'y';
                return 8;
            } else if value == f64::NEG_INFINITY {
                memory[offset] = '-';
                memory[offset + 1] = 'I';
                memory[offset + 2] = 'n';
                memory[offset + 3] = 'f';
                memory[offset + 4] = 'i';
                memory[offset + 5] = 'n';
                memory[offset + 6] = 'i';
                memory[offset + 7] = 't';
                memory[offset + 8] = 'y';
                return 9;
            } else if value != value {
                memory[offset] = 'N';
                memory[offset + 1] = 'a';
                memory[offset + 2] = 'N';
                return 3;
            }

            // Handle negative numbers
            if value < 0.0 {
                memory::<i8>[current_offset] = '-';
                current_offset += 1;
                remaining_value = -value;
            }

            // Handle zero
            if value == 0.0 {
                memory::<i8>[current_offset] = '0';
                return current_offset - offset + 1;
            }

            let mut exponent: i32 = 0;

            if remaining_value >= 1e21 || remaining_value < 1e-6 {
                return write_in_exponential_notation(remaining_value, current_offset);
            }

            // Split into integer and fractional parts
            let int_part: f64 = trunc!(remaining_value);
            let frac_part: f64 = remaining_value - int_part;

            // Convert integer part
            let mut int_digits: I32Array = [0; 20];  // Max digits for f64
            let mut int_count: i32 = 0;
            let mut int_val: f64 = int_part;
            let mut divided: f64;
            let mut truncated: f64;
            let mut digit_value: i32;
            let mut truncated_times_divisor: f64;

            let digit: i32;
            while int_val >= 1.0 {
                divided = int_val / divisor;
                truncated = trunc!(divided); // Floor the division
                truncated_times_divisor = truncated * divisor;
                digit_value = (trunc!(int_val) - trunc!(truncated_times_divisor)) as i32; // Last digit
                int_digits[int_count] = '0' + digit_value;
                int_count += 1;
                int_val = truncated; // Remove the last digit
            }

            // Write integer part in correct order
            let mut i: i32 = int_count - 1;
            while i >= 0 {
                memory::<i8>[current_offset] = int_digits[i];
                current_offset += 1;
                i -= 1;
            }

            // Handle fractional part if present
            if frac_part > 0.0 {
                memory::<i8>[current_offset] = '.';
                current_offset += 1;

                let mut remaining_frac: f64 = frac_part;
                let mut precision: i32 = 0;

                // Write up to 16 decimal places
                while (remaining_frac > 0.0) && (precision < 16) {
                    remaining_frac = remaining_frac * 10.0;
                    let digit = remaining_frac as i32;
                    memory::<i8>[current_offset] = ('0' as i32 + digit as i32);
                    current_offset = current_offset + 1;
                    remaining_frac = remaining_frac - digit as f64;
                    precision = precision + 1;
                }

                // walk back to remove trailing zeroes
                while memory::<i8>[current_offset - 1] == '0' {
                    current_offset -= 1;
                }
            }

            return current_offset - offset;
        }

        fn write_in_exponential_notation(value: f64, offset: i32) -> i32 {
            let mut exponent: i32 = 0;

            // Normalize value to 1.0 <= value < 10.0
            while value >= 10.0 {
                value = value / 10.0;
                exponent += 1;
            }
            while value < 1.0 && value != 0.0 {
                value = value * 10.0;
                exponent -= 1;
            }

            let mut chars_written: i32 = writeF64AsAscii(value, offset);

            // Write 'e' and exponent
            memory::<i8>[offset + chars_written] = 'e';
            chars_written += 1;

            chars_written += writeF64AsAscii(exponent as f64, offset + chars_written);
            return chars_written;
        }

        fn log_string(str: StaticString) {
            let args: JSArgs = create_arguments_1(str);
            log(args);
        }

        fn log(arguments: JSArgs) {
            let len: i32 = len!(arguments);
            let mut iovectors_offset: i32 = free_memory_offset;
            let original_offset: i32 = free_memory_offset;
            let mut offset: i32 = free_memory_offset + (len * 16);
            let mut handled: i32;
            let mut current: anyref;
            let mut val: i32;
            let mut num_val: f64;
            let mut written_length: i32;
            let mut number: Number;
            let mut static_str: StaticString;
            let mut str: String;
            let mut str_len: i32 = 0;
            let mut str_utf8_len: i32 = 0;
            let mut j: i32;
            let mut str_data: I32Array;

            let mut i: i32 = 0;
            while i < len {
                current = arguments[i];
                handled = 0;

                if ref_test!(current, BigInt) {
                    current = BigIntToString(current as BigInt, 10);
                    current = add_strings(current as String, create_string_from_array("n"));
                }

                if ref_test!(current, StaticString) {
                    static_str = current as StaticString;
                    str_utf8_len = utf16le_to_utf8(static_str.offset, static_str.length * 2, offset + static_str.length * 2);
                    memory[iovectors_offset] = offset + static_str.length * 2;
                    memory[iovectors_offset + 4] = str_utf8_len;
                    // we wrote to memory, now we have to advance the offset
                    offset += static_str.length * 2 + str_utf8_len;
                    free_memory_offset = offset;
                    iovectors_offset += 8;
                    handled = 1;
                } else {
                    str = ToString(current);
                    str_len = str.length;

                    // Copy string data to memory
                    j = 0;
                    str_data = str.data;
                    while j < str_len {
                        memory::<u16>[offset + (j * 2)] = str_data[j];
                        j += 1;
                    }

                    str_utf8_len = utf16le_to_utf8(offset, str_len * 2, offset + str_len * 2);

                    memory[iovectors_offset] = offset + str_len * 2;
                    memory[iovectors_offset + 4] = str_utf8_len;

                    offset += str_len * 2 + str_utf8_len;
                    free_memory_offset = offset;

                    iovectors_offset += 8;
                    handled = 1;
                }

                // Add space between arguments (except for last one)
                if i < len - 1 {
                    memory[iovectors_offset] = data!(" ");
                    memory[iovectors_offset + 4] = 1;
                    iovectors_offset += 8;
                }

                i += 1;
            }

            // Add newline at the end
            memory[iovectors_offset] = data!("\n");
            memory[iovectors_offset + 4] = 1;

            // Write to stdout
            write(1, original_offset, len * 2, 50);

            free_memory_offset = original_offset;
        }

        fn add_pollable(pollable: Pollable) -> i32 {
            let mut len: i32 = len!(pollables);

            let mut i: i32 = 0;
            while i < len {
                if ref_test!(pollables[i], null) {
                    // log(create_arguments_2(create_string_from_array("added pollable index:"), new_number(i as f64)));
                    // log(create_arguments_2(create_string_from_array("added pollable isNull:"), new_number(ref_test!(pollable, null) as f64)));
                    pollables[i] = pollable;
                    return pollable.id;
                }

                i += 1;
            }

            // No free space found, double array size
            let old_pollables: PollablesArray = pollables;
            pollables = [null; len * 2];

            // TODO: Replace with array.copy when implemented
            i = 0;
            while i < len {
                pollables[i] = old_pollables[i];
                i += 1;
            }

            return add_pollable(pollable);
        }

        fn find_pollable(id: i32) -> i32 {
            let len: i32 = len!(pollables);

            let mut i: i32 = 0;
            while i < len {
                let current: Nullable<Pollable> = pollables[i];
                if ref_test!(current, null) == 0 {
                    if current.id == id {
                        return i;
                    }
                }

                i += 1;
            }

            return -1;
        }

        fn execute_pollables(offset: i32) {
            let len: i32 = memory[offset];
            let mut current_offset: i32 = offset + 4;
            let mut index: i32;
            let func: anyref;

            let mut i: i32 = 0;
            while i < len {
                index = find_pollable(memory[current_offset]);

                if index != -1 {
                    func = pollables[index].func;
                    if ref_test!(func, Function) {
                        // TODO: handle this differently for arrow functions or binding
                        call_function(func, null, [], null);
                        return;
                    }
                    // TODO: handle async variant
                    throw!(JSException, 20002 as i31ref);
                }

                current_offset += 4;
                i += 1;
            }
        }

        fn clear_pollables(offset: i32) {
            let len: i32 = memory[offset];
            let mut current_offset: i32 = offset + 4;
            let mut index: i32;

            // log(create_arguments_2(create_string_from_array("clearing pollables, len:"), new_number(len as f64)));
            let mut i: i32 = 0;
            while i < len {
                 index = find_pollable(memory[current_offset]);

                if index != -1 {
                    // log(create_arguments_2(create_string_from_array("clearing pollable with index"), new_number(index as f64)));
                    pollables[index] = null;
                }

                current_offset += 4;
                i += 1;
            }
        }

        fn store_pollables(offset: i32) -> i32 {
            let len: i32 = len!(pollables);
            let mut current_offset: i32 = offset;
            let mut stored_length: i32 = 0;
            let mut current: Nullable<Pollable> = null;

            let mut i: i32 = 0;
            while i < len {
                current = pollables[i];
                if ref_test!(current, null) == 0 {
                    memory[current_offset] = current.id;
                    current_offset += 4;
                    stored_length += 1;
                }
                i += 1;
            }

            return stored_length;
        }

        fn set_timeout(func: anyref, duration_arg: anyref) -> Number {
            let duration: i64;
            if ref_test!(func, Function) {
                if ref_test!(duration_arg, Number) {
                    // Convert ms to ns
                    duration = (duration_arg as Number).value as i64 * 1000000;
                } else {
                    duration = 0;
                }

                let id: i32 = subscribe_duration(duration);
                let pollable_id: i32 = add_pollable(new_pollable(id, func));
                // log(create_arguments_1(create_string_from_array("added pollable for a timeout")));
                return new_number(pollable_id as f64);
            }

            throw!(JSException, 20001 as i31ref);
        }

        fn fs_set_timeout_from_arguments(arguments: JSArgs) -> Number {
            let callback: anyref = null;
            let duration: anyref = null;
            if len!(arguments) > 0 { callback = arguments[0]; }
            if len!(arguments) > 1 { duration = arguments[1]; }
            return set_timeout(callback, duration);
        }

        fn try_i31ref(r: anyref) -> i31ref {
            if ref_test!(r, i31ref) {
                return r as i31ref;
            }
            let result: i32 = -1;
            return result as i31ref;
        }

        fn op_minus(arg: anyref) -> anyref {
            let primitive: anyref = ToNumeric(arg);
            if ref_test!(primitive, BigInt) {
                let big: BigInt = primitive as BigInt;
                let digits: I32Array = big.digits;
                let negative: i32 = 0;
                if len!(digits) != 0 { negative = 1 - big.negative; }
                return BigInt { negative: negative, digits: digits };
            }
            let num: f64 = (primitive as Number).value;
            return new_number(-num);
        }

        // fn to_string(target: anyref) -> String {
        //     let static_str: StaticString;
        //     let result: anyref;
        //     if ref_test!(target, String) {
        //         return target as String;
        //     } else if ref_test!(target, StaticString) {
        //         static_str = target as StaticString;
        //         // If we only return static strings for stuff that is in memory, maybe
        //         // we could use it directly for fetching props
        //         return memory_to_string(static_str.offset, static_str.length);
        //     }
        //
        //     // TODO: handle the case where we don't get anything
        //     let to_string_func: Function = (get_property(target, data!("toString")) as Property).value as Function;
        //     // TODO: handle a case when toString does not return a String
        //     let result = call_function(to_string_func, target, create_arguments_0()), null;
        //
        //     if ref_test!(result, StaticString) {
        //         return memory_to_string((result as StaticString).offset, (result as StaticString).length);
        //     } else if ref_test!(result, String) {
        //         return result as String;
        //     }
        //
        //     throw!(JSException, 2222222 as i31ref);
        // }

        fn offset_to_string(target_offset: i32) -> Nullable<String> {
            let mut offset: i32 = data_offsets_offset;
            let mut current_offset: i32;
            let mut current_length: i32;
            let length: i32 = memory[offset];
            let mut i: i32 = 0;
            let mut j: i32;
            let result: String;
            let data: I32Array;

            offset += 4;

            while i < length {
                current_offset = memory[offset];
                current_length = memory[offset + 4];

                if current_offset == target_offset {
                    data = [0; current_length];
                    j = 0;
                    while j < current_length {
                        data[j] = memory::<u16>[current_offset + (j * 2)];
                        j+=1;
                    }

                    return String {
                        data: data,
                        length: current_length
                    };

                }

                offset += 8;
                i += 1;
            }

            return null as Nullable<String>;
        }

        fn get_data_offset_static_str(str: StaticString) -> i32 {
            let mut offset: i32 = data_offsets_offset;
            let str_offset: i32 = str.offset;
            let str_length: i32 = str.length;
            let mut current_offset: i32;
            let mut current_length: i32;
            let length: i32 = memory[offset];
            let mut i: i32 = 0;
            let mut j: i32;
            let mut found: i32 = 0;

            offset += 4;

            while i < length {
                current_offset = memory[offset];
                current_length = memory[offset + 4];

                if str_length == current_length {
                    j = 0;
                    found = 1;
                    while j < str_length {
                        if memory::<u16>[str_offset + j] != memory::<u16>[current_offset + j] {
                            found = 0;
                            j = str_length; // poor man's break
                        }

                        j += 2;
                    }

                    if found {
                        return str_offset;
                    }
                }

                i += 1;
                offset += 8;
            }

            // we can return 0 as we don't store anything at offset 0
            return 0;
        }

        fn get_data_offset_str(str: I32Array) -> i32 {
            if fs_string_index_mask != 0 {
                return fs_find_static_string(str);
            }
            let mut offset: i32 = data_offsets_offset;
            let length: i32 = memory[offset];
            let mut i: i32 = 0;
            let mut str_offset: i32;
            let mut str_length: i32;
            let mut target_length: i32 = len!(str);
            let mut j: i32;
            let mut found: i32 = 0;

            offset += 4;

            while i < length {
                str_offset = memory[offset];
                str_length = memory[offset + 4];

                if str_length == target_length {
                    j = 0;
                    found = 1;
                    while j < str_length {
                        if memory::<u16>[str_offset + (j * 2)] != str[j] {
                            found = 0;
                            j = str_length; // poor man's break
                        }

                        j += 1;
                    }

                    if found {
                        return str_offset;
                    }
                }

                i += 1;
                offset += 8;
            }

            // we can return 0 as we don't store anything at offset 0
            return 0;
        }

        fn fs_find_static_string(str: I32Array) -> i32 {
            let length: i32 = len!(str);
            let mut hash: i32 = -2128831035;
            let mut i: i32 = 0;
            while i < length {
                hash = (hash ^ str[i]) * 16777619;
                i += 1;
            }
            let mut slot: i32 = hash & fs_string_index_mask;
            let mut address: i32;
            let mut offset: i32;
            let mut found: i32;
            while 1 {
                address = fs_string_index_offset + slot * 8;
                offset = memory[address];
                if offset == 0 { return 0; }
                if memory[address + 4] == length {
                    i = 0;
                    found = 1;
                    while i < length {
                        if memory::<u16>[offset + i * 2] != str[i] {
                            found = 0;
                            break;
                        }
                        i += 1;
                    }
                    if found { return offset; }
                }
                slot = (slot + 1) & fs_string_index_mask;
            }
            return 0;
        }

        // This is not how the run loop will run in the future. `poll_many`
        // is supposed to wait for the next pollable to resolve, thus blocking
        // the execution. In order to do that on the host there has to be a way
        // to call async functions. The problem is that passing an async function
        // as an WebAssembly import doesn't await it. There are ways around it,
        // for example to use asyncify, but `wasm-opt` with asyncify crashes
        // when trying to optimize the project (I'm guessing due to exception handling
        // or GC proposals). So instead of running in a loop (like the commented code would suggest)
        // we're calling poll_many and the poll_many polyfill will call main_loop again
        //
        // This should be fixed once th code can be executed on a runtime with proper
        // WASI preview2 support
        #[export("main_loop")]
        fn main_loop() {
            let offset: i32 = free_memory_offset;
            // Shift offset to avoid overwriting pollables memory
            free_memory_offset = offset + (memory[offset] * 4) + 4;  // N 32-bit numbers + length

            // log(create_arguments_2(create_string_from_array("started processing pollables, len:"), new_number(memory[offset] as f64)));

            execute_pollables(offset);

            process_thenables();

            clear_pollables(offset);

            // Restore original free_memory_offset
            free_memory_offset = offset;

            let length: i32 = store_pollables(free_memory_offset);

            poll_many(offset, length, offset);
        }

        fn setup_jawsm_global_object() {
            let JAWSM: anyref = create_object();
            declare_variable(global_scope as Scope, data!("JAWSM"), JAWSM, VARIABLE_CONST);

            set_property(JAWSM, data!("ToLength"),
                create_property_function(global_scope as Scope, JAWSM_ToLength, null));
            set_property(JAWSM, data!("ToObject"),
                create_property_function(global_scope as Scope, JAWSM_ToObject, null));
            set_property(JAWSM, data!("LengthOfArrayLike"),
                create_property_function(global_scope as Scope, JAWSM_LengthOfArrayLike, null));
            set_property(JAWSM, data!("TrySetArrayLength"),
                create_property_function(global_scope as Scope, JAWSM_TrySetArrayLength, null));
            set_property(JAWSM, data!("DoesNotExceedSafeInteger"),
                create_property_function(global_scope as Scope, JAWSM_DoesNotExceedSafeInteger, null));
            set_property(JAWSM, data!("ToAbsoluteIndex"),
                create_property_function(global_scope as Scope, JAWSM_ToAbsoluteIndex, null));
            set_property(JAWSM, data!("ToString"),
                create_property_function(global_scope as Scope, JAWSM_ToString, null));
            set_property(JAWSM, data!("ArrayBufferCopyBytes"),
                create_property_function(global_scope as Scope, JAWSM_ArrayBufferCopyBytes, null));
            set_property(JAWSM, data!("CreateCall3"),
                create_property_function(global_scope as Scope, JAWSM_CreateCall3, null));
        }

        fn setup_math_namespace() {
            let Math: anyref = create_object();
            declare_variable(global_scope as Scope, data!("Math"), Math, VARIABLE_CONST);

            // Immutable intrinsic constants are shared by all accesses in this
            // instance and have non-writable, non-enumerable descriptors.
            set_property(Math, data!("E"), create_bare_property(new_number(2.718281828459045 as f64)));
            set_property(Math, data!("PI"), create_bare_property(new_number(3.141592653589793 as f64)));
            set_property(Math, data!("LN2"), create_bare_property(new_number(0.6931471805599453 as f64)));
            set_property(Math, data!("LN10"), create_bare_property(new_number(2.302585092994046 as f64)));
            set_property(Math, data!("LOG2E"), create_bare_property(new_number(1.4426950408889634 as f64)));
            set_property(Math, data!("LOG10E"), create_bare_property(new_number(0.4342944819032518 as f64)));
            set_property(Math, data!("SQRT2"), create_bare_property(new_number(1.4142135623730951 as f64)));
            set_property(Math, data!("SQRT1_2"), create_bare_property(new_number(0.7071067811865476 as f64)));

            set_property(Math, data!("fround"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Math_fround, null), data!("fround"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(Math, data!("imul"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Math_imul, null), data!("imul"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(Math, data!("clz32"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Math_clz32, null), data!("clz32"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(Math, data!("abs"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Math_abs, null), data!("abs"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(Math, data!("sign"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Math_sign, null), data!("sign"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(Math, data!("ceil"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Math_ceil, null), data!("ceil"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(Math, data!("floor"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Math_floor, null), data!("floor"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(Math, data!("trunc"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Math_trunc, null), data!("trunc"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(Math, data!("round"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Math_round, null), data!("round"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
        }

        fn install_globals() {
            global_scope = new_scope(null);
            fs_global_lexical_filter = 0 as i64;
            // Bootstrap both prototype objects before creating any built-in
            // function, so Object.prototype methods inherit .call/.apply too.
            global_object_prototype = create_object();
            let function_proto: Function = new_function(global_scope as Scope, Function_prototype_call, null);
            function_proto.properties = create_propertymap();
            function_proto.own_prototype = global_object_prototype;
            function_proto.builtin = 3;
            set_property(function_proto, data!("length"), Property { value: new_number(0), flags: PROPERTY_CONFIGURABLE, key: 0 });
            set_property(function_proto, data!("name"), Property { value: new_static_string(data!(""), 0), flags: PROPERTY_CONFIGURABLE, key: 0 });
            global_function_prototype = function_proto;
            global_object_prototype = create_object_prototype();
            global_function_prototype = create_function_prototype();
            fs_throw_type_error_function = fs_named_builtin(
                new_function(global_scope as Scope, fs_throw_type_error, null), data!(""), 0,
            );
            // %ThrowTypeError% is the realm's shared poison pill. Its own
            // metadata is immutable and the function itself is non-extensible.
            // Keep using the same function for strict arguments.callee and
            // Function.prototype's restricted caller/arguments accessors.
            set_property(fs_throw_type_error_function as Function, data!("length"), Property {
                value: new_number(0), flags: 0, key: 0,
            });
            set_property(fs_throw_type_error_function as Function, data!("name"), Property {
                value: ToString(offset_to_string(data!(""))), flags: 0, key: 0,
            });
            fs_prevent_extensions(fs_throw_type_error_function as Function);
            fs_throw_type_error_accessor = AccessorMethod {
                get: fs_throw_type_error_function,
                set: fs_throw_type_error_function,
            };
            set_property(global_function_prototype as Function, data!("caller"), Property {
                value: fs_throw_type_error_accessor as AccessorMethod,
                flags: PROPERTY_IS_GETTER | PROPERTY_IS_SETTER | PROPERTY_CONFIGURABLE,
                key: 0,
            });
            set_property(global_function_prototype as Function, data!("arguments"), Property {
                value: fs_throw_type_error_accessor as AccessorMethod,
                flags: PROPERTY_IS_GETTER | PROPERTY_IS_SETTER | PROPERTY_CONFIGURABLE,
                key: 0,
            });

            setup_jawsm_global_object();
            setup_math_namespace();

            let function_constructor: Function = new_function(global_scope as Scope, Function_constructor, null);
            fs_function_constructor = function_constructor;
            function_constructor.properties = create_propertymap();
            function_constructor.builtin = 1;
            set_property(function_constructor, data!("prototype"), create_bare_property(global_function_prototype));
            let constructor_property: Property = create_property(function_constructor);
            constructor_property.flags = PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE;
            set_property(global_function_prototype, data!("constructor"), constructor_property);
            let name_property: Property = create_bare_property(new_static_string(data!("Function"), 8));
            name_property.flags = PROPERTY_CONFIGURABLE;
            set_property(function_constructor, data!("name"), name_property);
            let length_property: Property = create_bare_property(new_number(1 as f64));
            length_property.flags = PROPERTY_CONFIGURABLE;
            set_property(function_constructor, data!("length"), length_property);
            declare_variable(global_scope as Scope, data!("Function"), function_constructor, VARIABLE_VAR);
            let async_function_constructor: Function = fs_named_builtin(
                new_function(global_scope as Scope, Function_constructor, null),
                data!("AsyncFunction"), 1,
            );
            // Like Function, the dynamic AsyncFunction constructor is an
            // intrinsic constructor even though dynamic source compilation is
            // currently unsupported by this AOT runtime.
            async_function_constructor.builtin = async_function_constructor.builtin & -3;
            async_function_constructor.own_prototype = fs_function_constructor;
            global_async_function_constructor = async_function_constructor;
            let promise_constructor: Function = new_function(global_scope as Scope, Promise_constructor, null);
            let generator_constructor: Function = fs_named_builtin(new_function(global_scope as Scope, Generator_constructor, null), data!("GeneratorFunction"), 1);
            // This runtime currently implements the dynamic constructor as a
            // stub, but its intrinsic identity and prototype descriptors are
            // still exposed through generator functions.
            generator_constructor.builtin = generator_constructor.builtin & -3;
            global_generator_constructor = generator_constructor;
            let async_generator_constructor: Function = new_function(global_scope as Scope, AsyncGenerator_constructor, null);
            global_async_generator_constructor = async_generator_constructor;
            let object_constructor: Function = new_function(global_scope as Scope, Object_constructor, null);
            let array_constructor: Function = new_function(global_scope as Scope, Array_constructor, null);
            let symbol_constructor: Function = new_function(global_scope as Scope, Symbol_constructor, null);
            symbol_constructor.builtin = 2;
            let number_constructor: Function = new_function(global_scope as Scope, Number_constructor, null);
            let string_constructor: Function = new_function(global_scope as Scope, String_constructor, null);
            let bigint_constructor: Function = fs_named_builtin(new_function(global_scope as Scope, BigInt_constructor, null), data!("BigInt"), 1);
            let boolean_constructor: Function = fs_named_builtin(new_function(global_scope as Scope, Boolean_constructor, null), data!("Boolean"), 1);
            boolean_constructor.builtin = 1;
            let error_constructor: Function = fs_named_builtin(new_function(global_scope as Scope, Error_constructor, null), data!("Error"), 1);
            error_constructor.builtin = error_constructor.builtin & -3;
            let reference_error_constructor: Function = fs_named_builtin(new_function(global_scope as Scope, ReferenceError_constructor, null), data!("ReferenceError"), 1);
            reference_error_constructor.builtin = reference_error_constructor.builtin & -3;
            let type_error_constructor: Function = fs_named_builtin(new_function(global_scope as Scope, TypeError_constructor, null), data!("TypeError"), 1);
            type_error_constructor.builtin = type_error_constructor.builtin & -3;
            let range_error_constructor: Function = fs_named_builtin(new_function(global_scope as Scope, RangeError_constructor, null), data!("RangeError"), 1);
            range_error_constructor.builtin = range_error_constructor.builtin & -3;
            let syntax_error_constructor: Function = fs_named_builtin(new_function(global_scope as Scope, SyntaxError_constructor, null), data!("SyntaxError"), 1);
            syntax_error_constructor.builtin = syntax_error_constructor.builtin & -3;
            let eval_error_constructor: Function = fs_named_builtin(new_function(global_scope as Scope, EvalError_constructor, null), data!("EvalError"), 1);
            let uri_error_constructor: Function = fs_named_builtin(new_function(global_scope as Scope, URIError_constructor, null), data!("URIError"), 1);
            let aggregate_error_constructor: Function = fs_named_builtin(new_function(global_scope as Scope, AggregateError_constructor, null), data!("AggregateError"), 2);
            let suppressed_error_constructor: Function = fs_named_builtin(new_function(global_scope as Scope, SuppressedError_constructor, null), data!("SuppressedError"), 3);
            eval_error_constructor.builtin = eval_error_constructor.builtin & -3;
            uri_error_constructor.builtin = uri_error_constructor.builtin & -3;
            aggregate_error_constructor.builtin = aggregate_error_constructor.builtin & -3;
            suppressed_error_constructor.builtin = suppressed_error_constructor.builtin & -3;
            eval_error_constructor.own_prototype = error_constructor;
            uri_error_constructor.own_prototype = error_constructor;
            aggregate_error_constructor.own_prototype = error_constructor;
            suppressed_error_constructor.own_prototype = error_constructor;

            global_symbol_prototype = create_symbol_prototype(symbol_constructor);
            setup_symbol_constructor(symbol_constructor);
            install_function_has_instance();

            let reflect: Object = create_object();
            set_property(reflect, data!("defineProperty"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_defineProperty, null), data!("defineProperty"), 3),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            set_property(reflect, data!("get"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_get, null), data!("get"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            set_property(reflect, data!("getPrototypeOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_getPrototypeOf, null), data!("getPrototypeOf"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            set_property(reflect, data!("getOwnPropertyDescriptor"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_getOwnPropertyDescriptor, null), data!("getOwnPropertyDescriptor"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            set_property(reflect, data!("ownKeys"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_ownKeys, null), data!("ownKeys"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            set_property(reflect, data!("has"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_has, null), data!("has"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            set_property(reflect, data!("deleteProperty"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_deleteProperty, null), data!("deleteProperty"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(reflect, data!("preventExtensions"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_preventExtensions, null), data!("preventExtensions"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(reflect, data!("isExtensible"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_isExtensible, null), data!("isExtensible"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(reflect, data!("setPrototypeOf"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_setPrototypeOf, null), data!("setPrototypeOf"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(reflect, data!("set"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_set, null), data!("set"), 3),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            set_property(reflect, data!("construct"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_construct, null), data!("construct"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            set_property(reflect, data!("apply"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Reflect_apply, null), data!("apply"), 3),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE,
                key: 0
            });
            set_property_sym(reflect, symbol_to_string_tag as Symbol, Property {
                value: new_static_string(data!("Reflect"), 7), flags: PROPERTY_CONFIGURABLE, key: 0
            });
            declare_variable(global_scope as Scope, data!("Reflect"), reflect, VARIABLE_VAR);

            promise_prototype = create_promise_prototype();
            generator_prototype = create_generator_prototype();
            async_generator_prototype = create_async_generator_prototype();
            global_array_prototype = create_array_prototype();
            global_number_prototype = create_number_prototype();
            set_property(global_number_prototype as Object, data!("constructor"), Property {
                value: number_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            global_boolean_prototype = create_boolean_prototype(boolean_constructor);
            // String iterators are initialized before binary globals. Materialize
            // their shared base prototype here so string prototype construction
            // does not depend on the later typed-array setup order.
            global_iterator_prototype = create_iterator_prototype();
            generator_prototype.own_prototype = global_iterator_prototype as Object;
            generator_function_prototype = create_generator_function_prototype();
            set_property(generator_constructor, data!("prototype"), Property {
                value: generator_function_prototype as Object,
                flags: 0,
                key: 0,
            });
            set_property(generator_prototype as Object, data!("constructor"), Property {
                value: generator_function_prototype as Object,
                flags: PROPERTY_CONFIGURABLE,
                key: 0,
            });
            async_function_prototype = create_async_function_prototype();
            set_property(async_function_constructor, data!("prototype"), Property {
                value: async_function_prototype as Object,
                flags: 0,
                key: 0,
            });
            global_string_prototype = create_string_prototype();
            set_property(global_string_prototype as Object, data!("constructor"), Property {
                value: string_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            global_bigint_prototype = create_bigint_prototype();
            set_property(global_bigint_prototype as Object, data!("constructor"), Property {
                value: bigint_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(bigint_constructor, data!("prototype"), create_bare_property(global_bigint_prototype));
            set_property(bigint_constructor, data!("asIntN"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, BigInt_asIntN, null), data!("asIntN"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(bigint_constructor, data!("asUintN"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, BigInt_asUintN, null), data!("asUintN"), 2),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            set_property(promise_constructor, data!("prototype"), create_bare_property(promise_prototype));
            set_property(async_generator_constructor, data!("prototype"), create_bare_property(async_generator_prototype));
            set_property(object_constructor, data!("prototype"), create_bare_property(global_object_prototype));
            set_property(global_object_prototype as Object, data!("constructor"), Property {
                value: object_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            setup_array_constructor(array_constructor);
            set_property(number_constructor, data!("prototype"), create_bare_property(global_number_prototype));
            set_property(boolean_constructor, data!("prototype"), create_bare_property(global_boolean_prototype));
            set_property(string_constructor, data!("prototype"), create_bare_property(global_string_prototype));
            set_property(string_constructor, data!("raw"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_raw, null), data!("raw"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(string_constructor, data!("fromCharCode"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_fromCharCode, null), data!("fromCharCode"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            set_property(string_constructor, data!("fromCodePoint"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, String_fromCodePoint, null), data!("fromCodePoint"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });

            let error_prototype: Object = Object_create(global_scope as Scope, null, create_arguments_1(global_object_prototype), null) as Object;
            set_property(error_prototype, data!("constructor"), Property { value: error_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(error_prototype, data!("name"), Property { value: new_static_string(data!("Error"), 5), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(error_prototype, data!("message"), Property { value: create_empty_string(), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(error_prototype, data!("toString"), Property { value: fs_named_builtin(new_function(global_scope as Scope, Error_toString, null), data!("toString"), 0), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(error_constructor, data!("prototype"), create_bare_property(error_prototype));

            let reference_error_prototype: Object = Object_create(global_scope as Scope, null, create_arguments_1(error_prototype), null) as Object;
            set_property(reference_error_prototype, data!("constructor"), Property { value: reference_error_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(reference_error_prototype, data!("name"), Property { value: new_static_string(data!("ReferenceError"), 14), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(reference_error_prototype, data!("message"), Property { value: create_empty_string(), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(reference_error_constructor, data!("prototype"), create_bare_property(reference_error_prototype));

            let type_error_prototype: Object = Object_create(global_scope as Scope, null, create_arguments_1(error_prototype), null) as Object;
            set_property(type_error_prototype, data!("constructor"), Property { value: type_error_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(type_error_prototype, data!("name"), Property { value: new_static_string(data!("TypeError"), 9), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(type_error_prototype, data!("message"), Property { value: create_empty_string(), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(type_error_constructor, data!("prototype"), create_bare_property(type_error_prototype));

            let range_error_prototype: Object = Object_create(global_scope as Scope, null, create_arguments_1(error_prototype), null) as Object;
            set_property(range_error_prototype, data!("constructor"), Property { value: range_error_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(range_error_prototype, data!("name"), Property { value: new_static_string(data!("RangeError"), 10), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(range_error_prototype, data!("message"), Property { value: create_empty_string(), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(range_error_constructor, data!("prototype"), create_bare_property(range_error_prototype));
            let syntax_error_prototype: Object = Object_create(global_scope as Scope, null, create_arguments_1(error_prototype), null) as Object;
            set_property(syntax_error_prototype, data!("constructor"), Property { value: syntax_error_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(syntax_error_prototype, data!("name"), Property { value: new_static_string(data!("SyntaxError"), 11), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(syntax_error_prototype, data!("message"), Property { value: create_empty_string(), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(syntax_error_constructor, data!("prototype"), create_bare_property(syntax_error_prototype));
            let eval_error_prototype: Object = Object_create(global_scope as Scope, null, create_arguments_1(error_prototype), null) as Object;
            set_property(eval_error_prototype, data!("constructor"), Property { value: eval_error_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(eval_error_prototype, data!("name"), Property { value: new_static_string(data!("EvalError"), 9), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(eval_error_prototype, data!("message"), Property { value: create_empty_string(), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(eval_error_constructor, data!("prototype"), create_bare_property(eval_error_prototype));
            let uri_error_prototype: Object = Object_create(global_scope as Scope, null, create_arguments_1(error_prototype), null) as Object;
            set_property(uri_error_prototype, data!("constructor"), Property { value: uri_error_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(uri_error_prototype, data!("name"), Property { value: new_static_string(data!("URIError"), 8), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(uri_error_prototype, data!("message"), Property { value: create_empty_string(), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(uri_error_constructor, data!("prototype"), create_bare_property(uri_error_prototype));
            let aggregate_error_prototype: Object = Object_create(global_scope as Scope, null, create_arguments_1(error_prototype), null) as Object;
            set_property(aggregate_error_prototype, data!("constructor"), Property { value: aggregate_error_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(aggregate_error_prototype, data!("name"), Property { value: new_static_string(data!("AggregateError"), 14), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(aggregate_error_prototype, data!("message"), Property { value: create_empty_string(), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(aggregate_error_constructor, data!("prototype"), create_bare_property(aggregate_error_prototype));
            let suppressed_error_prototype: Object = Object_create(global_scope as Scope, null, create_arguments_1(error_prototype), null) as Object;
            set_property(suppressed_error_prototype, data!("constructor"), Property { value: suppressed_error_constructor, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(suppressed_error_prototype, data!("name"), Property { value: new_static_string(data!("SuppressedError"), 15), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(suppressed_error_prototype, data!("message"), Property { value: create_empty_string(), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(suppressed_error_constructor, data!("prototype"), create_bare_property(suppressed_error_prototype));
            fs_reference_error_constructor = reference_error_constructor;
            fs_type_error_constructor = type_error_constructor;
            fs_range_error_constructor = range_error_constructor;
            fs_syntax_error_constructor = syntax_error_constructor;
            fs_eval_error_constructor = eval_error_constructor;
            fs_uri_error_constructor = uri_error_constructor;
            fs_reference_error_prototype = reference_error_prototype;
            fs_type_error_prototype = type_error_prototype;
            fs_range_error_prototype = range_error_prototype;
            fs_syntax_error_prototype = syntax_error_prototype;
            fs_eval_error_prototype = eval_error_prototype;
            fs_uri_error_prototype = uri_error_prototype;
            fs_aggregate_error_prototype = aggregate_error_prototype;
            fs_suppressed_error_prototype = suppressed_error_prototype;
            fs_error_prototype = error_prototype;
            fs_error_data_marker = create_object();
            set_property(error_constructor, data!("isError"), Property {
                value: fs_named_builtin(new_function(global_scope as Scope, Error_isError, null), data!("isError"), 1),
                flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            fs_error_constructor = error_constructor;
            fs_aggregate_error_constructor = aggregate_error_constructor;
            fs_suppressed_error_constructor = suppressed_error_constructor;
            fs_object_constructor = object_constructor;
            fs_array_constructor = array_constructor;
            fs_number_constructor = number_constructor;
            fs_boolean_constructor = boolean_constructor;
            fs_string_constructor = string_constructor;
            fs_promise_constructor = promise_constructor;
            fs_error_cause_key = create_string_from_array("cause");

            declare_variable(global_scope as Scope, data!("Promise"), promise_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("Object"), object_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("Error"), error_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("Array"), array_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("Number"), number_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("Infinity"), new_number(f64::INFINITY), VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("String"), string_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("BigInt"), bigint_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("Boolean"), boolean_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("Symbol"), symbol_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("ReferenceError"), reference_error_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("TypeError"), type_error_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("RangeError"), range_error_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("SyntaxError"), syntax_error_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("EvalError"), eval_error_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("URIError"), uri_error_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("AggregateError"), aggregate_error_constructor, VARIABLE_CONST);
            declare_variable(global_scope as Scope, data!("SuppressedError"), suppressed_error_constructor, VARIABLE_CONST);
            let escape_function: Function = fs_named_builtin(new_function(global_scope as Scope, Global_escape, null), data!("escape"), 1);
            declare_variable(global_scope as Scope, data!("escape"), escape_function, VARIABLE_VAR);
            let unescape_function: Function = fs_named_builtin(new_function(global_scope as Scope, Global_unescape, null), data!("unescape"), 1);
            declare_variable(global_scope as Scope, data!("unescape"), unescape_function, VARIABLE_VAR);
            let parse_int: Function = new_function(global_scope as Scope, Global_parseInt, null);
            parse_int.builtin = 2;
            declare_variable(global_scope as Scope, data!("parseInt"), parse_int, VARIABLE_VAR);
            set_property(number_constructor, data!("parseInt"), create_property(parse_int));
            let parse_float: Function = fs_named_builtin(new_function(global_scope as Scope, Global_parseFloat, null), data!("parseFloat"), 1);
            declare_variable(global_scope as Scope, data!("parseFloat"), parse_float, VARIABLE_VAR);
            set_property(number_constructor, data!("parseFloat"), Property { value: parse_float, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            declare_variable(global_scope as Scope, data!("isNaN"), fs_named_builtin(new_function(global_scope as Scope, Global_isNaN, null), data!("isNaN"), 1), VARIABLE_VAR);
            declare_variable(global_scope as Scope, data!("isFinite"), fs_named_builtin(new_function(global_scope as Scope, Global_isFinite, null), data!("isFinite"), 1), VARIABLE_VAR);
            set_property(number_constructor, data!("isNaN"), Property { value: fs_named_builtin(new_function(global_scope as Scope, Number_isNaN, null), data!("isNaN"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(number_constructor, data!("isFinite"), Property { value: fs_named_builtin(new_function(global_scope as Scope, Number_isFinite, null), data!("isFinite"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(number_constructor, data!("isInteger"), Property { value: fs_named_builtin(new_function(global_scope as Scope, Number_isInteger, null), data!("isInteger"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            set_property(number_constructor, data!("isSafeInteger"), Property { value: fs_named_builtin(new_function(global_scope as Scope, Number_isSafeInteger, null), data!("isSafeInteger"), 1), flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0 });
            // These intrinsic constants are non-writable, non-enumerable, and
            // non-configurable. Explicit f64 locals preserve all IEEE bits.
            let number_max: f64 = 1.7976931348623157e308;
            let number_min: f64 = 5e-324;
            let number_epsilon: f64 = 2.220446049250313e-16;
            let number_max_safe: f64 = 9007199254740991.0;
            set_property(number_constructor, data!("MAX_VALUE"), create_bare_property(new_number(number_max)));
            set_property(number_constructor, data!("MIN_VALUE"), create_bare_property(new_number(number_min)));
            set_property(number_constructor, data!("EPSILON"), create_bare_property(new_number(number_epsilon)));
            set_property(number_constructor, data!("MAX_SAFE_INTEGER"), create_bare_property(new_number(number_max_safe)));
            set_property(number_constructor, data!("MIN_SAFE_INTEGER"), create_bare_property(new_number(-number_max_safe)));
            set_property(number_constructor, data!("POSITIVE_INFINITY"), create_bare_property(new_number(f64::INFINITY)));
            set_property(number_constructor, data!("NEGATIVE_INFINITY"), create_bare_property(new_number(f64::NEG_INFINITY)));
            set_property(number_constructor, data!("NaN"), create_bare_property(new_number(f64::NAN)));

            setup_object_constructor(object_constructor);
            setup_disposable_stack();
            fs_setup_binary_globals();

            global_this = create_global_this();
            let scope: Scope = global_scope as Scope;
            variablemap_set(scope, fs_binding_metadata(data!("globalThis"), VARIABLE_VAR), global_this);
            variablemap_set(scope, fs_binding_metadata(data!("undefined"), VARIABLE_VAR), null);
            variablemap_set(scope, fs_binding_metadata(data!("NaN"), VARIABLE_VAR), new_number(f64::NAN));
            // The globals installed before the object existed are object-backed
            // properties, not lexical constants. Publish their original values
            // with the standard attributes and release the redundant roots.
            let entries: EntriesArray = scope.entries;
            let object: GlobalThis = global_this as GlobalThis;
            let i: i32 = 0;
            while i < scope.size {
                let name: i32 = fs_binding_key(entries[i * 2]);
                let value: anyref = entries[i * 2 + 1];
                let flags: i32 = PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE;
                if name == data!("Infinity") || name == data!("NaN") || name == data!("undefined") { flags = 0; }
                propertymap_set(object.properties, name, Property { value: value, flags: flags, key: 0 });
                entries[i * 2] = fs_binding_metadata(name, VARIABLE_VAR | VARIABLE_GLOBAL_OBJECT);
                entries[i * 2 + 1] = null;
                i += 1;
            }
            // Date and JSON are initialized by the guest runtime scripts.
            // Preinstall their standard global descriptors so those scripts'
            // `var` declarations preserve the configurable built-in properties.
            propertymap_set(object.properties, data!("Date"), Property {
                value: null, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
            propertymap_set(object.properties, data!("JSON"), Property {
                value: null, flags: PROPERTY_WRITABLE | PROPERTY_CONFIGURABLE, key: 0
            });
        }

        #[export("wasi:cli/run@0.2.1#run")]
        fn outer_init() -> i32 {
            try {
                install_globals();
                init();

                process_thenables();

                let offset: i32 = free_memory_offset;
                free_memory_offset = offset + (len!(pollables) * 4) + 4;  // N 32-bit numbers + length
                let length: i32 = store_pollables(offset);
                poll_many(offset, length, offset);
                free_memory_offset = offset;

                return 0;
            }
            catch(JSException, error: anyref) {
                let message: anyref = get_property_value(error, data!("message"));

                if !ref_test!(message, null) {
                    let args: JSArgs = create_arguments_2(
                        new_static_string(data!("error encountered"), 17),
                        message
                    );
                    log(args);
                } else {
                    let args: JSArgs = create_arguments_2(
                        new_static_string(data!("error encountered"), 17),
                        error
                    );
                    log(args);
                }
                throw!(JSException, error);
                return 1;
            }

            return 0;
        }

        #[export("_start")]
        fn start() {
            proc_exit(outer_init());
        }
    }
}
