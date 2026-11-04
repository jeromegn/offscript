Based on crates.io wast 262.0.0 (Bytecode Alliance wasm-tools).
Local changes expose immutable external function resolution and resolved body encoding for bounded streaming compilation. Instruction encoders and resolution rules are unchanged.
Identifier namespaces (`names.rs`) hash with an FxHash-style hasher instead of SipHash; the maps are only looked up, never iterated, so output is unchanged.
