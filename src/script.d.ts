declare const console: {
  log(...values: unknown[]): void;
  info(...values: unknown[]): void;
  debug(...values: unknown[]): void;
  warn(...values: unknown[]): void;
  error(...values: unknown[]): void;
  dir(item?: unknown, options?: Record<string, unknown>): void;
  dirxml(...values: unknown[]): void;
  trace(...values: unknown[]): void;
  assert(condition?: unknown, ...values: unknown[]): void;
  clear(): void;
  count(label?: string): void;
  countReset(label?: string): void;
  group(...label: unknown[]): void;
  groupCollapsed(...label: unknown[]): void;
  groupEnd(): void;
  time(label?: string): void;
  timeLog(label?: string, ...values: unknown[]): void;
  timeEnd(label?: string): void;
  table(tabularData?: unknown, properties?: readonly string[]): void;
};
declare function print(value: unknown): void;
/** The WebAssembly JavaScript API, as lib.dom.d.ts declares it, without streaming. */
declare namespace WebAssembly {
  type BufferSource = ArrayBufferLike | ArrayBufferView;
  type ImportExportKind = "function" | "global" | "memory" | "table" | "tag";
  type TableKind = "anyfunc" | "externref";
  interface ValueTypeMap {
    anyfunc: Function | null;
    externref: any;
    f32: number;
    f64: number;
    i32: number;
    i64: bigint;
    v128: never;
  }
  type ValueType = keyof ValueTypeMap;
  type ExportValue = Function | GlobalValue<any> | Memory<ArrayBufferLike> | Table;
  type ImportValue = ExportValue | number | bigint;
  type Exports = Record<string, ExportValue>;
  type Imports = Record<string, Record<string, ImportValue>>;
  interface CompileOptions { builtins?: string[]; importedStringConstants?: string | null; }
  interface ModuleExportDescriptor { name: string; kind: ImportExportKind; }
  interface ModuleImportDescriptor { module: string; name: string; kind: ImportExportKind; }
  interface InstantiatedSource { module: Module; instance: Instance; }

  interface Module {}
  var Module: {
    prototype: Module;
    new(bytes: BufferSource, options?: CompileOptions): Module;
    customSections(module: Module, name: string): ArrayBuffer[];
    exports(module: Module): ModuleExportDescriptor[];
    imports(module: Module): ModuleImportDescriptor[];
  };
  interface Instance { readonly exports: Exports; }
  var Instance: { prototype: Instance; new(module: Module, imports?: Imports): Instance };

  interface MemoryDescriptor { initial: number; maximum?: number; shared?: boolean; }
  interface Memory<TBuffer extends ArrayBufferLike = ArrayBuffer> {
    readonly buffer: TBuffer;
    grow(delta: number): number;
    toFixedLengthBuffer(): TBuffer;
    toResizableBuffer(): TBuffer;
  }
  var Memory: {
    prototype: Memory;
    new(descriptor: MemoryDescriptor & { maximum: number; shared: true }): Memory<SharedArrayBuffer>;
    new(descriptor: MemoryDescriptor): Memory;
  };
  interface TableDescriptor { element: TableKind; initial: number; maximum?: number; }
  interface Table<T = any> {
    readonly length: number;
    get(index: number): T;
    set(index: number, value?: T): void;
    grow(delta: number, value?: T): number;
  }
  var Table: { prototype: Table; new(descriptor: TableDescriptor, value?: any): Table };
  /** A global of any value type, including those ValueType has no name for. */
  interface GlobalValue<T> { value: T; valueOf(): T; }
  interface GlobalDescriptor<T extends ValueType = ValueType> { value: T; mutable?: boolean; }
  interface Global<T extends ValueType = ValueType> extends GlobalValue<ValueTypeMap[T]> {}
  var Global: {
    prototype: Global;
    new<T extends ValueType = ValueType>(descriptor: GlobalDescriptor<T>, value?: ValueTypeMap[T]): Global<T>;
  };
  interface Tag {}
  var Tag: { prototype: Tag; new(type: { parameters: ValueType[] }): Tag };
  interface Exception {
    readonly stack: string | undefined;
    is(tag: Tag): boolean;
    getArg(tag: Tag, index: number): any;
  }
  var Exception: { prototype: Exception; new(tag: Tag, payload: any[], options?: { traceStack?: boolean }): Exception };
  /** An exported function JavaScript cannot call: its signature has v128 or exnref values. */
  interface UncallableFunction { readonly name: string; readonly length: number; }

  interface CompileError extends Error {}
  var CompileError: { prototype: CompileError; new(message?: string): CompileError; (message?: string): CompileError };
  interface LinkError extends Error {}
  var LinkError: { prototype: LinkError; new(message?: string): LinkError; (message?: string): LinkError };
  interface RuntimeError extends Error {}
  var RuntimeError: { prototype: RuntimeError; new(message?: string): RuntimeError; (message?: string): RuntimeError };

  function validate(bytes: BufferSource, options?: CompileOptions): boolean;
  function compile(bytes: BufferSource, options?: CompileOptions): Promise<Module>;
  function instantiate(bytes: BufferSource, imports?: Imports, options?: CompileOptions): Promise<InstantiatedSource>;
  function instantiate(module: Module, imports?: Imports): Promise<Instance>;
}
