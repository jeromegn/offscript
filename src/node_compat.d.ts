// Ambient declarations for Offscript's Node.js compatibility layer
// (Milestone 1): Buffer, process, setImmediate and the node:buffer, events,
// path, url, querystring, string_decoder, assert, timers and process modules.
//
// This is a global script (no top-level import or export), so it can be
// concatenated after script.d.ts and http/host.d.ts. It deliberately does not
// redeclare names that http/host.d.ts owns (setTimeout, clearTimeout, URL,
// URLSearchParams, TextEncoder, AbortSignal, ...); node:url and node:timers
// declare their own structurally compatible copies instead.
//
// Every ambient module below uses explicit `export` modifiers, because a
// module body that contains an export declaration does not export its other
// declarations implicitly.

// ---------------------------------------------------------------------------
// Globals
// ---------------------------------------------------------------------------

type BufferEncoding =
  | "ascii"
  | "utf8"
  | "utf-8"
  | "utf16le"
  | "utf-16le"
  | "ucs2"
  | "ucs-2"
  | "base64"
  | "base64url"
  | "latin1"
  | "binary"
  | "hex";

/** A value that converts to `T` through `valueOf()`, as `Buffer.from` accepts. */
type WithImplicitCoercion<T> = T | { valueOf(): T };

interface Buffer<TArrayBuffer extends ArrayBufferLike = ArrayBufferLike> extends Uint8Array<TArrayBuffer> {
  write(string: string, encoding?: BufferEncoding): number;
  write(string: string, offset: number, encoding?: BufferEncoding): number;
  write(string: string, offset: number, length: number, encoding?: BufferEncoding): number;
  toString(encoding?: BufferEncoding, start?: number, end?: number): string;
  toJSON(): { type: "Buffer"; data: number[] };
  equals(otherBuffer: Uint8Array): boolean;
  compare(
    target: Uint8Array,
    targetStart?: number,
    targetEnd?: number,
    sourceStart?: number,
    sourceEnd?: number,
  ): -1 | 0 | 1;
  copy(target: Uint8Array, targetStart?: number, sourceStart?: number, sourceEnd?: number): number;
  /** Shares memory with this buffer, like `subarray` (deprecated in Node.js). */
  slice(start?: number, end?: number): Buffer<ArrayBuffer>;
  subarray(start?: number, end?: number): Buffer<TArrayBuffer>;
  fill(value: string | Uint8Array | number, offset?: number, end?: number, encoding?: BufferEncoding): this;
  fill(value: string, encoding: BufferEncoding): this;
  indexOf(value: string | number | Uint8Array, byteOffset?: number, encoding?: BufferEncoding): number;
  lastIndexOf(value: string | number | Uint8Array, byteOffset?: number, encoding?: BufferEncoding): number;
  includes(value: string | number | Uint8Array, byteOffset?: number, encoding?: BufferEncoding): boolean;
  swap16(): this;
  swap32(): this;
  swap64(): this;

  readBigUInt64BE(offset?: number): bigint;
  readBigUInt64LE(offset?: number): bigint;
  readBigUint64BE(offset?: number): bigint;
  readBigUint64LE(offset?: number): bigint;
  readBigInt64BE(offset?: number): bigint;
  readBigInt64LE(offset?: number): bigint;
  readUIntBE(offset: number, byteLength: number): number;
  readUIntLE(offset: number, byteLength: number): number;
  readUintBE(offset: number, byteLength: number): number;
  readUintLE(offset: number, byteLength: number): number;
  readIntBE(offset: number, byteLength: number): number;
  readIntLE(offset: number, byteLength: number): number;
  readUInt8(offset?: number): number;
  readUint8(offset?: number): number;
  readUInt16BE(offset?: number): number;
  readUInt16LE(offset?: number): number;
  readUint16BE(offset?: number): number;
  readUint16LE(offset?: number): number;
  readUInt32BE(offset?: number): number;
  readUInt32LE(offset?: number): number;
  readUint32BE(offset?: number): number;
  readUint32LE(offset?: number): number;
  readInt8(offset?: number): number;
  readInt16BE(offset?: number): number;
  readInt16LE(offset?: number): number;
  readInt32BE(offset?: number): number;
  readInt32LE(offset?: number): number;
  readFloatBE(offset?: number): number;
  readFloatLE(offset?: number): number;
  readDoubleBE(offset?: number): number;
  readDoubleLE(offset?: number): number;

  writeBigUInt64BE(value: bigint, offset?: number): number;
  writeBigUInt64LE(value: bigint, offset?: number): number;
  writeBigUint64BE(value: bigint, offset?: number): number;
  writeBigUint64LE(value: bigint, offset?: number): number;
  writeBigInt64BE(value: bigint, offset?: number): number;
  writeBigInt64LE(value: bigint, offset?: number): number;
  writeUIntBE(value: number, offset: number, byteLength: number): number;
  writeUIntLE(value: number, offset: number, byteLength: number): number;
  writeUintBE(value: number, offset: number, byteLength: number): number;
  writeUintLE(value: number, offset: number, byteLength: number): number;
  writeIntBE(value: number, offset: number, byteLength: number): number;
  writeIntLE(value: number, offset: number, byteLength: number): number;
  writeUInt8(value: number, offset?: number): number;
  writeUint8(value: number, offset?: number): number;
  writeUInt16BE(value: number, offset?: number): number;
  writeUInt16LE(value: number, offset?: number): number;
  writeUint16BE(value: number, offset?: number): number;
  writeUint16LE(value: number, offset?: number): number;
  writeUInt32BE(value: number, offset?: number): number;
  writeUInt32LE(value: number, offset?: number): number;
  writeUint32BE(value: number, offset?: number): number;
  writeUint32LE(value: number, offset?: number): number;
  writeInt8(value: number, offset?: number): number;
  writeInt16BE(value: number, offset?: number): number;
  writeInt16LE(value: number, offset?: number): number;
  writeInt32BE(value: number, offset?: number): number;
  writeInt32LE(value: number, offset?: number): number;
  writeFloatBE(value: number, offset?: number): number;
  writeFloatLE(value: number, offset?: number): number;
  writeDoubleBE(value: number, offset?: number): number;
  writeDoubleLE(value: number, offset?: number): number;
}

interface BufferConstructor {
  /** Views `arrayBuffer` without copying. */
  from<TArrayBuffer extends ArrayBufferLike>(
    arrayBuffer: WithImplicitCoercion<TArrayBuffer>,
    byteOffset?: number,
    length?: number,
  ): Buffer<TArrayBuffer>;
  from(data: Uint8Array | ArrayLike<number> | Iterable<number>): Buffer<ArrayBuffer>;
  from(data: WithImplicitCoercion<Uint8Array | ArrayLike<number> | string>): Buffer<ArrayBuffer>;
  from(string: WithImplicitCoercion<string>, encoding?: BufferEncoding): Buffer<ArrayBuffer>;
  of(...items: number[]): Buffer<ArrayBuffer>;
  alloc(size: number, fill?: string | Uint8Array | number, encoding?: BufferEncoding): Buffer<ArrayBuffer>;
  allocUnsafe(size: number): Buffer<ArrayBuffer>;
  allocUnsafeSlow(size: number): Buffer<ArrayBuffer>;
  concat(list: readonly Uint8Array[], totalLength?: number): Buffer<ArrayBuffer>;
  copyBytesFrom(view: NodeJS.TypedArray, offset?: number, length?: number): Buffer<ArrayBuffer>;
  isBuffer(obj: unknown): obj is Buffer;
  isEncoding(encoding: string): encoding is BufferEncoding;
  byteLength(
    string: string | NodeJS.ArrayBufferView | ArrayBufferLike,
    encoding?: BufferEncoding,
  ): number;
  compare(buf1: Uint8Array, buf2: Uint8Array): -1 | 0 | 1;
  poolSize: number;
  readonly prototype: Buffer;
}

declare const Buffer: BufferConstructor;

declare namespace NodeJS {
  interface Dict<T> {
    [key: string]: T | undefined;
  }

  interface ReadOnlyDict<T> {
    readonly [key: string]: T | undefined;
  }

  type TypedArray =
    | Uint8Array
    | Uint8ClampedArray
    | Uint16Array
    | Uint32Array
    | Int8Array
    | Int16Array
    | Int32Array
    | BigUint64Array
    | BigInt64Array
    | Float32Array
    | Float64Array;

  type ArrayBufferView = TypedArray | DataView;

  /** The parts of an AbortSignal that Node.js APIs read. */
  interface AbortSignalLike {
    readonly aborted: boolean;
    readonly reason: unknown;
  }

  interface Abortable {
    signal?: AbortSignalLike | undefined;
  }

  interface ErrnoException extends Error {
    errno?: number | undefined;
    code?: string | undefined;
    path?: string | undefined;
    syscall?: string | undefined;
  }

  interface CallSite {
    getThis(): unknown;
    getTypeName(): string | null;
    getFunctionName(): string | null;
    getMethodName(): string | null;
    getFileName(): string | undefined;
    getLineNumber(): number | null;
    getColumnNumber(): number | null;
    isToplevel(): boolean;
    isEval(): boolean;
    isNative(): boolean;
    isConstructor(): boolean;
  }

  interface EventEmitter {
    addListener(eventName: string | symbol, listener: (...args: any[]) => void): this;
    on(eventName: string | symbol, listener: (...args: any[]) => void): this;
    once(eventName: string | symbol, listener: (...args: any[]) => void): this;
    prependListener(eventName: string | symbol, listener: (...args: any[]) => void): this;
    prependOnceListener(eventName: string | symbol, listener: (...args: any[]) => void): this;
    removeListener(eventName: string | symbol, listener: (...args: any[]) => void): this;
    off(eventName: string | symbol, listener: (...args: any[]) => void): this;
    removeAllListeners(eventName?: string | symbol): this;
    setMaxListeners(n: number): this;
    getMaxListeners(): number;
    listeners(eventName: string | symbol): Function[];
    rawListeners(eventName: string | symbol): Function[];
    emit(eventName: string | symbol, ...args: any[]): boolean;
    listenerCount(eventName: string | symbol, listener?: Function): number;
    eventNames(): (string | symbol)[];
  }

  interface ReadableStream extends EventEmitter {
    readable: boolean;
    read(size?: number): string | Buffer;
    setEncoding(encoding: BufferEncoding): this;
    pause(): this;
    resume(): this;
    isPaused(): boolean;
    pipe<T extends WritableStream>(destination: T, options?: { end?: boolean | undefined }): T;
    unpipe(destination?: WritableStream): this;
    unshift(chunk: string | Uint8Array, encoding?: BufferEncoding): void;
    wrap(oldStream: ReadableStream): this;
    [Symbol.asyncIterator](): AsyncIterableIterator<string | Buffer>;
  }

  interface WritableStream extends EventEmitter {
    writable: boolean;
    write(buffer: Uint8Array | string, cb?: (err?: Error | null) => void): boolean;
    write(str: string, encoding?: BufferEncoding, cb?: (err?: Error | null) => void): boolean;
    end(cb?: () => void): this;
    end(data: string | Uint8Array, cb?: () => void): this;
    end(str: string, encoding?: BufferEncoding, cb?: () => void): this;
  }

  interface ReadWriteStream extends ReadableStream, WritableStream {}

  /** `process.stdout` and `process.stderr`. */
  interface WriteStream extends WritableStream {
    readonly fd: number;
    isTTY?: boolean | undefined;
    columns?: number | undefined;
    rows?: number | undefined;
  }

  /** `process.stdin`. */
  interface ReadStream extends ReadableStream {
    readonly fd: number;
    isTTY?: boolean | undefined;
  }

  interface HRTime {
    (time?: [number, number]): [number, number];
    bigint(): bigint;
  }

  interface MemoryUsageFn {
    (): MemoryUsage;
    rss(): number;
  }

  interface MemoryUsage {
    rss: number;
    heapTotal: number;
    heapUsed: number;
    external: number;
    arrayBuffers: number;
  }

  interface CpuUsage {
    user: number;
    system: number;
  }

  interface ProcessEnv extends Dict<string> {
    TZ?: string | undefined;
  }

  interface ProcessVersions extends Dict<string> {
    node: string;
    v8: string;
    uv: string;
    zlib: string;
    modules: string;
  }

  interface ProcessRelease {
    name: string;
    sourceUrl?: string | undefined;
    headersUrl?: string | undefined;
    libUrl?: string | undefined;
    lts?: string | undefined;
  }

  interface ProcessFeatures {
    readonly inspector: boolean;
    readonly ipv6: boolean;
    readonly tls: boolean;
    readonly typescript: "strip" | "transform" | false;
  }

  interface EmitWarningOptions {
    type?: string | undefined;
    code?: string | undefined;
    detail?: string | undefined;
    ctor?: Function | undefined;
  }

  type Platform =
    | "aix"
    | "android"
    | "darwin"
    | "freebsd"
    | "haiku"
    | "linux"
    | "openbsd"
    | "sunos"
    | "win32"
    | "cygwin"
    | "netbsd";

  type Architecture =
    | "arm"
    | "arm64"
    | "ia32"
    | "loong64"
    | "mips"
    | "mipsel"
    | "ppc"
    | "ppc64"
    | "riscv64"
    | "s390"
    | "s390x"
    | "x64";

  type Signals =
    | "SIGABRT"
    | "SIGALRM"
    | "SIGBUS"
    | "SIGCHLD"
    | "SIGCONT"
    | "SIGFPE"
    | "SIGHUP"
    | "SIGILL"
    | "SIGINT"
    | "SIGIO"
    | "SIGIOT"
    | "SIGKILL"
    | "SIGPIPE"
    | "SIGPOLL"
    | "SIGPROF"
    | "SIGPWR"
    | "SIGQUIT"
    | "SIGSEGV"
    | "SIGSTKFLT"
    | "SIGSTOP"
    | "SIGSYS"
    | "SIGTERM"
    | "SIGTRAP"
    | "SIGTSTP"
    | "SIGTTIN"
    | "SIGTTOU"
    | "SIGUNUSED"
    | "SIGURG"
    | "SIGUSR1"
    | "SIGUSR2"
    | "SIGVTALRM"
    | "SIGWINCH"
    | "SIGXCPU"
    | "SIGXFSZ"
    | "SIGBREAK"
    | "SIGLOST"
    | "SIGINFO";

  interface Process extends EventEmitter {
    readonly stdout: WriteStream;
    readonly stderr: WriteStream;
    readonly stdin: ReadStream;
    argv: string[];
    argv0: string;
    execArgv: string[];
    execPath: string;
    env: ProcessEnv;
    exitCode?: number | string | null | undefined;
    readonly pid: number;
    readonly ppid: number;
    readonly platform: Platform;
    readonly arch: Architecture;
    readonly version: string;
    readonly versions: ProcessVersions;
    readonly release: ProcessRelease;
    readonly features: ProcessFeatures;
    readonly config: { readonly [key: string]: unknown };
    title: string;
    hrtime: HRTime;
    memoryUsage: MemoryUsageFn;
    cwd(): string;
    chdir(directory: string): void;
    exit(code?: number | string | null): never;
    abort(): never;
    kill(pid: number, signal?: Signals | number): true;
    nextTick(callback: Function, ...args: any[]): void;
    uptime(): number;
    cpuUsage(previousValue?: CpuUsage): CpuUsage;
    umask(): number;
    umask(mask: string | number): number;
    emitWarning(warning: string | Error, ctor?: Function): void;
    emitWarning(warning: string | Error, type?: string, ctor?: Function): void;
    emitWarning(warning: string | Error, type?: string, code?: string, ctor?: Function): void;
    emitWarning(warning: string | Error, options?: EmitWarningOptions): void;
    getuid?: (() => number) | undefined;
    getgid?: (() => number) | undefined;
    geteuid?: (() => number) | undefined;
    getegid?: (() => number) | undefined;

    addListener(event: "beforeExit", listener: (code: number) => void): this;
    addListener(event: "exit", listener: (code: number) => void): this;
    addListener(event: "warning", listener: (warning: Error) => void): this;
    addListener(event: "uncaughtException", listener: (error: Error, origin: string) => void): this;
    addListener(event: "unhandledRejection", listener: (reason: unknown, promise: Promise<unknown>) => void): this;
    addListener(event: Signals, listener: (signal: Signals) => void): this;
    addListener(eventName: string | symbol, listener: (...args: any[]) => void): this;
    on(event: "beforeExit", listener: (code: number) => void): this;
    on(event: "exit", listener: (code: number) => void): this;
    on(event: "warning", listener: (warning: Error) => void): this;
    on(event: "uncaughtException", listener: (error: Error, origin: string) => void): this;
    on(event: "unhandledRejection", listener: (reason: unknown, promise: Promise<unknown>) => void): this;
    on(event: Signals, listener: (signal: Signals) => void): this;
    on(eventName: string | symbol, listener: (...args: any[]) => void): this;
    once(event: "beforeExit", listener: (code: number) => void): this;
    once(event: "exit", listener: (code: number) => void): this;
    once(event: "warning", listener: (warning: Error) => void): this;
    once(event: "uncaughtException", listener: (error: Error, origin: string) => void): this;
    once(event: "unhandledRejection", listener: (reason: unknown, promise: Promise<unknown>) => void): this;
    once(event: Signals, listener: (signal: Signals) => void): this;
    once(eventName: string | symbol, listener: (...args: any[]) => void): this;
    emit(event: "beforeExit", code: number): boolean;
    emit(event: "exit", code: number): boolean;
    emit(event: "warning", warning: Error): boolean;
    emit(eventName: string | symbol, ...args: any[]): boolean;
  }

  interface RefCounted {
    ref(): this;
    unref(): this;
  }

  interface Timer extends RefCounted {
    hasRef(): boolean;
    refresh(): this;
    [Symbol.toPrimitive](): number;
  }

  /** What `setTimeout` and `setInterval` from node:timers return. */
  interface Timeout extends Timer {
    close(): this;
  }

  /** What `setImmediate` returns. */
  interface Immediate extends RefCounted {
    hasRef(): boolean;
  }
}

declare const process: NodeJS.Process;

declare function setImmediate<TArgs extends unknown[]>(
  callback: (...args: TArgs) => void,
  ...args: TArgs
): NodeJS.Immediate;

declare function clearImmediate(immediateId: NodeJS.Immediate | undefined): void;

declare const global: typeof globalThis;

// ---------------------------------------------------------------------------
// node:buffer
// ---------------------------------------------------------------------------

declare module "node:buffer" {
  const Buffer_: BufferConstructor;
  type Buffer_<TArrayBuffer extends ArrayBufferLike = ArrayBufferLike> = Buffer<TArrayBuffer>;
  export { Buffer_ as Buffer };

  export type TranscodeEncoding = "ascii" | "utf8" | "utf-8" | "utf16le" | "utf-16le" | "ucs2" | "ucs-2" | "latin1" | "binary";

  export const kMaxLength: number;
  export const kStringMaxLength: number;
  export let INSPECT_MAX_BYTES: number;
  export const constants: {
    readonly MAX_LENGTH: number;
    readonly MAX_STRING_LENGTH: number;
  };

  export function atob(data: string): string;
  export function btoa(data: string): string;
  export function isUtf8(input: NodeJS.ArrayBufferView | ArrayBufferLike): boolean;
  export function isAscii(input: NodeJS.ArrayBufferView | ArrayBufferLike): boolean;
  export function transcode(source: Uint8Array, fromEnc: TranscodeEncoding, toEnc: TranscodeEncoding): Buffer<ArrayBuffer>;

  const buffer: {
    Buffer: BufferConstructor;
    kMaxLength: number;
    kStringMaxLength: number;
    INSPECT_MAX_BYTES: number;
    constants: typeof constants;
    atob: typeof atob;
    btoa: typeof btoa;
    isUtf8: typeof isUtf8;
    isAscii: typeof isAscii;
    transcode: typeof transcode;
  };
  export default buffer;
}

declare module "buffer" {
  export * from "node:buffer";
  export { default } from "node:buffer";
}

// ---------------------------------------------------------------------------
// node:events
// ---------------------------------------------------------------------------

declare module "node:events" {
  export interface EventEmitterOptions {
    /** Route promise rejections from async listeners to the "error" event. */
    captureRejections?: boolean | undefined;
  }

  export interface StaticEventEmitterOptions extends NodeJS.Abortable {}

  export interface StaticEventEmitterIteratorOptions extends StaticEventEmitterOptions {
    close?: string[] | undefined;
    highWaterMark?: number | undefined;
    lowWaterMark?: number | undefined;
  }

  export class EventEmitter implements NodeJS.EventEmitter {
    constructor(options?: EventEmitterOptions);

    static EventEmitter: typeof EventEmitter;
    static defaultMaxListeners: number;
    static captureRejections: boolean;
    static readonly errorMonitor: unique symbol;
    static readonly captureRejectionSymbol: unique symbol;
    static once(
      emitter: NodeJS.EventEmitter,
      eventName: string | symbol,
      options?: StaticEventEmitterOptions,
    ): Promise<any[]>;
    static on(
      emitter: NodeJS.EventEmitter,
      eventName: string | symbol,
      options?: StaticEventEmitterIteratorOptions,
    ): AsyncIterableIterator<any[]>;
    /** @deprecated Use `emitter.listenerCount(eventName)`. */
    static listenerCount(emitter: NodeJS.EventEmitter, eventName: string | symbol): number;
    static getEventListeners(emitter: NodeJS.EventEmitter, eventName: string | symbol): Function[];
    static getMaxListeners(emitter: NodeJS.EventEmitter): number;
    static setMaxListeners(n?: number, ...eventTargets: NodeJS.EventEmitter[]): void;

    addListener(eventName: string | symbol, listener: (...args: any[]) => void): this;
    on(eventName: string | symbol, listener: (...args: any[]) => void): this;
    once(eventName: string | symbol, listener: (...args: any[]) => void): this;
    prependListener(eventName: string | symbol, listener: (...args: any[]) => void): this;
    prependOnceListener(eventName: string | symbol, listener: (...args: any[]) => void): this;
    removeListener(eventName: string | symbol, listener: (...args: any[]) => void): this;
    off(eventName: string | symbol, listener: (...args: any[]) => void): this;
    removeAllListeners(eventName?: string | symbol): this;
    setMaxListeners(n: number): this;
    getMaxListeners(): number;
    listeners(eventName: string | symbol): Function[];
    rawListeners(eventName: string | symbol): Function[];
    emit(eventName: string | symbol, ...args: any[]): boolean;
    listenerCount(eventName: string | symbol, listener?: Function): number;
    eventNames(): (string | symbol)[];
  }

  export function once(
    emitter: NodeJS.EventEmitter,
    eventName: string | symbol,
    options?: StaticEventEmitterOptions,
  ): Promise<any[]>;
  export function on(
    emitter: NodeJS.EventEmitter,
    eventName: string | symbol,
    options?: StaticEventEmitterIteratorOptions,
  ): AsyncIterableIterator<any[]>;
  /** @deprecated Use `emitter.listenerCount(eventName)`. */
  export function listenerCount(emitter: NodeJS.EventEmitter, eventName: string | symbol): number;
  export function getEventListeners(emitter: NodeJS.EventEmitter, eventName: string | symbol): Function[];
  export function getMaxListeners(emitter: NodeJS.EventEmitter): number;
  export function setMaxListeners(n?: number, ...eventTargets: NodeJS.EventEmitter[]): void;
  export const errorMonitor: typeof EventEmitter.errorMonitor;
  export const captureRejectionSymbol: typeof EventEmitter.captureRejectionSymbol;
  export let defaultMaxListeners: number;
  export let captureRejections: boolean;

  export default EventEmitter;
}

declare module "events" {
  export * from "node:events";
  export { default } from "node:events";
}

// ---------------------------------------------------------------------------
// node:path
// ---------------------------------------------------------------------------

declare module "node:path" {
  export interface ParsedPath {
    /** The root of the path, such as "/" or "c:\\". */
    root: string;
    /** The full directory path, such as "/home/user/dir". */
    dir: string;
    /** The file name including extension, such as "index.html". */
    base: string;
    /** The extension, such as ".html". */
    ext: string;
    /** The file name without extension, such as "index". */
    name: string;
  }

  export interface FormatInputPathObject {
    root?: string | undefined;
    dir?: string | undefined;
    base?: string | undefined;
    ext?: string | undefined;
    name?: string | undefined;
  }

  export interface PlatformPath {
    normalize(path: string): string;
    join(...paths: string[]): string;
    resolve(...paths: string[]): string;
    matchesGlob(path: string, pattern: string): boolean;
    isAbsolute(path: string): boolean;
    relative(from: string, to: string): string;
    dirname(path: string): string;
    basename(path: string, suffix?: string): string;
    extname(path: string): string;
    readonly sep: "\\" | "/";
    readonly delimiter: ";" | ":";
    parse(path: string): ParsedPath;
    format(pathObject: FormatInputPathObject): string;
    toNamespacedPath(path: string): string;
    readonly posix: PlatformPath;
    readonly win32: PlatformPath;
  }

  const path: PlatformPath;
  export default path;

  export const normalize: PlatformPath["normalize"];
  export const join: PlatformPath["join"];
  export const resolve: PlatformPath["resolve"];
  export const matchesGlob: PlatformPath["matchesGlob"];
  export const isAbsolute: PlatformPath["isAbsolute"];
  export const relative: PlatformPath["relative"];
  export const dirname: PlatformPath["dirname"];
  export const basename: PlatformPath["basename"];
  export const extname: PlatformPath["extname"];
  export const sep: PlatformPath["sep"];
  export const delimiter: PlatformPath["delimiter"];
  export const parse: PlatformPath["parse"];
  export const format: PlatformPath["format"];
  export const toNamespacedPath: PlatformPath["toNamespacedPath"];
  export const posix: PlatformPath;
  export const win32: PlatformPath;
}

declare module "path" {
  export * from "node:path";
  export { default } from "node:path";
}

// Each flavor has the same shape as node:path; its default export and named
// functions are that flavor's implementation.
declare module "node:path/posix" {
  export * from "node:path";
  import { posix } from "node:path";
  export default posix;
}

declare module "path/posix" {
  export * from "node:path/posix";
  export { default } from "node:path/posix";
}

declare module "node:path/win32" {
  export * from "node:path";
  import { win32 } from "node:path";
  export default win32;
}

declare module "path/win32" {
  export * from "node:path/win32";
  export { default } from "node:path/win32";
}

// ---------------------------------------------------------------------------
// node:querystring
// ---------------------------------------------------------------------------

declare module "node:querystring" {
  export interface StringifyOptions {
    encodeURIComponent?: ((str: string) => string) | undefined;
  }

  export interface ParseOptions {
    /** The most keys to parse; 0 removes the limit. Defaults to 1000. */
    maxKeys?: number | undefined;
    decodeURIComponent?: ((str: string) => string) | undefined;
  }

  export interface ParsedUrlQuery extends NodeJS.Dict<string | string[]> {}

  export interface ParsedUrlQueryInput
    extends NodeJS.Dict<
      | string
      | number
      | boolean
      | bigint
      | readonly string[]
      | readonly number[]
      | readonly boolean[]
      | readonly bigint[]
      | null
    > {}

  export function stringify(
    obj?: ParsedUrlQueryInput | null,
    sep?: string | null,
    eq?: string | null,
    options?: StringifyOptions,
  ): string;
  export function parse(
    str: string,
    sep?: string | null,
    eq?: string | null,
    options?: ParseOptions,
  ): ParsedUrlQuery;
  export const encode: typeof stringify;
  export const decode: typeof parse;
  export function escape(str: string): string;
  export function unescape(str: string): string;

  const querystring: {
    stringify: typeof stringify;
    parse: typeof parse;
    encode: typeof stringify;
    decode: typeof parse;
    escape: typeof escape;
    unescape: typeof unescape;
  };
  export default querystring;
}

declare module "querystring" {
  export * from "node:querystring";
  export { default } from "node:querystring";
}

// ---------------------------------------------------------------------------
// node:url
// ---------------------------------------------------------------------------

declare module "node:url" {
  import { ParsedUrlQuery, ParsedUrlQueryInput } from "node:querystring";

  // The WHATWG classes, matching the globals in http/host.d.ts so that
  // values flow between them.
  export class URLSearchParams implements Iterable<[string, string]> {
    constructor(init?: string | Record<string, string> | Iterable<[string, string]>);
    readonly size: number;
    append(name: string, value: string): void;
    get(name: string): string | null;
    getAll(name: string): string[];
    has(name: string, value?: string): boolean;
    delete(name: string, value?: string): void;
    set(name: string, value: string): void;
    sort(): void;
    toString(): string;
    keys(): IterableIterator<string>;
    values(): IterableIterator<string>;
    entries(): IterableIterator<[string, string]>;
    [Symbol.iterator](): IterableIterator<[string, string]>;
    forEach(callback: (value: string, key: string, parent: URLSearchParams) => void, thisArg?: unknown): void;
  }

  export class URL {
    constructor(input: string | URL, base?: string | URL);
    href: string;
    readonly origin: string;
    protocol: string;
    username: string;
    password: string;
    host: string;
    hostname: string;
    port: string;
    pathname: string;
    search: string;
    hash: string;
    readonly searchParams: URLSearchParams;
    toString(): string;
    toJSON(): string;
    static canParse(input: string | URL, base?: string | URL): boolean;
    static parse(input: string | URL, base?: string | URL): URL | null;
  }

  /** The legacy `url.parse` result. */
  export interface Url {
    protocol: string | null;
    slashes: boolean | null;
    auth: string | null;
    host: string | null;
    port: string | null;
    hostname: string | null;
    hash: string | null;
    search: string | null;
    query: string | null | ParsedUrlQuery;
    pathname: string | null;
    path: string | null;
    href: string;
  }

  export interface UrlWithStringQuery extends Url {
    query: string | null;
  }

  export interface UrlWithParsedQuery extends Url {
    query: ParsedUrlQuery;
  }

  /** The legacy `url.format` input. */
  export interface UrlObject {
    auth?: string | null | undefined;
    hash?: string | null | undefined;
    host?: string | null | undefined;
    hostname?: string | null | undefined;
    href?: string | null | undefined;
    pathname?: string | null | undefined;
    protocol?: string | null | undefined;
    search?: string | null | undefined;
    slashes?: boolean | null | undefined;
    port?: string | number | null | undefined;
    query?: string | null | ParsedUrlQueryInput | undefined;
  }

  export interface URLFormatOptions {
    auth?: boolean | undefined;
    fragment?: boolean | undefined;
    search?: boolean | undefined;
    unicode?: boolean | undefined;
  }

  export interface FileUrlToPathOptions {
    windows?: boolean | undefined;
  }

  export interface PathToFileUrlOptions {
    windows?: boolean | undefined;
  }

  export interface UrlToHttpOptions {
    protocol: string;
    hostname: string;
    hash: string;
    search: string;
    pathname: string;
    path: string;
    href: string;
    port?: number | undefined;
    auth?: string | undefined;
  }

  /** @deprecated Use the WHATWG URL API. */
  export function parse(urlString: string): UrlWithStringQuery;
  /** @deprecated Use the WHATWG URL API. */
  export function parse(urlString: string, parseQueryString: false, slashesDenoteHost?: boolean): UrlWithStringQuery;
  /** @deprecated Use the WHATWG URL API. */
  export function parse(urlString: string, parseQueryString: true, slashesDenoteHost?: boolean): UrlWithParsedQuery;
  /** @deprecated Use the WHATWG URL API. */
  export function parse(urlString: string, parseQueryString: boolean, slashesDenoteHost?: boolean): Url;
  export function format(urlObject: URL, options?: URLFormatOptions): string;
  export function format(urlObject: UrlObject | string): string;
  /** @deprecated Use the WHATWG URL API. */
  export function resolve(from: string, to: string): string;
  export function domainToASCII(domain: string): string;
  export function domainToUnicode(domain: string): string;
  export function fileURLToPath(url: string | URL, options?: FileUrlToPathOptions): string;
  export function pathToFileURL(path: string, options?: PathToFileUrlOptions): URL;
  export function urlToHttpOptions(url: URL): UrlToHttpOptions;

  const url: {
    URL: typeof URL;
    URLSearchParams: typeof URLSearchParams;
    parse: typeof parse;
    format: typeof format;
    resolve: typeof resolve;
    domainToASCII: typeof domainToASCII;
    domainToUnicode: typeof domainToUnicode;
    fileURLToPath: typeof fileURLToPath;
    pathToFileURL: typeof pathToFileURL;
    urlToHttpOptions: typeof urlToHttpOptions;
  };
  export default url;
}

declare module "url" {
  export * from "node:url";
  export { default } from "node:url";
}

// ---------------------------------------------------------------------------
// node:string_decoder
// ---------------------------------------------------------------------------

declare module "node:string_decoder" {
  export class StringDecoder {
    constructor(encoding?: BufferEncoding);
    readonly encoding: BufferEncoding;
    /** Decodes `buffer`, holding back an incomplete trailing character. */
    write(buffer: string | NodeJS.ArrayBufferView | ArrayBuffer): string;
    /** Flushes held-back bytes, replacing an incomplete character. */
    end(buffer?: string | NodeJS.ArrayBufferView | ArrayBuffer): string;
  }

  const string_decoder: { StringDecoder: typeof StringDecoder };
  export default string_decoder;
}

declare module "string_decoder" {
  export * from "node:string_decoder";
  export { default } from "node:string_decoder";
}

// ---------------------------------------------------------------------------
// node:assert
// ---------------------------------------------------------------------------

declare module "node:assert" {
  export interface AssertionErrorOptions {
    message?: string | undefined;
    actual?: unknown;
    expected?: unknown;
    operator?: string | undefined;
    stackStartFn?: Function | undefined;
  }

  export class AssertionError extends Error {
    constructor(options: AssertionErrorOptions);
    actual: unknown;
    expected: unknown;
    operator: string;
    generatedMessage: boolean;
    code: "ERR_ASSERTION";
  }

  /** An error constructor, a RegExp, a validation function or an object of expected properties. */
  export type AssertPredicate =
    | RegExp
    | (new (...args: any[]) => object)
    | ((thrown: unknown) => boolean)
    | object
    | Error;

  // Assertions shared by legacy and strict mode.
  interface AssertCommon {
    ok(value: unknown, message?: string | Error): asserts value;
    fail(message?: string | Error): never;
    strictEqual<T>(actual: unknown, expected: T, message?: string | Error): asserts actual is T;
    notStrictEqual(actual: unknown, expected: unknown, message?: string | Error): void;
    deepStrictEqual<T>(actual: unknown, expected: T, message?: string | Error): asserts actual is T;
    notDeepStrictEqual(actual: unknown, expected: unknown, message?: string | Error): void;
    partialDeepStrictEqual(actual: unknown, expected: unknown, message?: string | Error): void;
    throws(block: () => unknown, message?: string | Error): void;
    throws(block: () => unknown, error: AssertPredicate, message?: string | Error): void;
    doesNotThrow(block: () => unknown, message?: string | Error): void;
    doesNotThrow(block: () => unknown, error: AssertPredicate, message?: string | Error): void;
    rejects(block: (() => Promise<unknown>) | Promise<unknown>, message?: string | Error): Promise<void>;
    rejects(
      block: (() => Promise<unknown>) | Promise<unknown>,
      error: AssertPredicate,
      message?: string | Error,
    ): Promise<void>;
    doesNotReject(block: (() => Promise<unknown>) | Promise<unknown>, message?: string | Error): Promise<void>;
    doesNotReject(
      block: (() => Promise<unknown>) | Promise<unknown>,
      error: AssertPredicate,
      message?: string | Error,
    ): Promise<void>;
    ifError(value: unknown): asserts value is null | undefined;
    match(value: string, regExp: RegExp, message?: string | Error): void;
    doesNotMatch(value: string, regExp: RegExp, message?: string | Error): void;
    AssertionError: typeof AssertionError;
    strict: StrictAssert;
  }

  /** The node:assert default export: legacy (loose) equality. */
  export interface Assert extends AssertCommon {
    (value: unknown, message?: string | Error): asserts value;
    equal(actual: unknown, expected: unknown, message?: string | Error): void;
    notEqual(actual: unknown, expected: unknown, message?: string | Error): void;
    deepEqual(actual: unknown, expected: unknown, message?: string | Error): void;
    notDeepEqual(actual: unknown, expected: unknown, message?: string | Error): void;
  }

  /** `assert.strict` and the node:assert/strict default export. */
  export interface StrictAssert extends AssertCommon {
    (value: unknown, message?: string | Error): asserts value;
    equal<T>(actual: unknown, expected: T, message?: string | Error): asserts actual is T;
    notEqual(actual: unknown, expected: unknown, message?: string | Error): void;
    deepEqual<T>(actual: unknown, expected: T, message?: string | Error): asserts actual is T;
    notDeepEqual(actual: unknown, expected: unknown, message?: string | Error): void;
  }

  const assert: Assert;
  export default assert;

  export const ok: Assert["ok"];
  export const fail: Assert["fail"];
  export const equal: Assert["equal"];
  export const notEqual: Assert["notEqual"];
  export const deepEqual: Assert["deepEqual"];
  export const notDeepEqual: Assert["notDeepEqual"];
  export const strictEqual: Assert["strictEqual"];
  export const notStrictEqual: Assert["notStrictEqual"];
  export const deepStrictEqual: Assert["deepStrictEqual"];
  export const notDeepStrictEqual: Assert["notDeepStrictEqual"];
  export const partialDeepStrictEqual: Assert["partialDeepStrictEqual"];
  export const throws: Assert["throws"];
  export const doesNotThrow: Assert["doesNotThrow"];
  export const rejects: Assert["rejects"];
  export const doesNotReject: Assert["doesNotReject"];
  export const ifError: Assert["ifError"];
  export const match: Assert["match"];
  export const doesNotMatch: Assert["doesNotMatch"];
  export const strict: StrictAssert;
}

declare module "assert" {
  export * from "node:assert";
  export { default } from "node:assert";
}

declare module "node:assert/strict" {
  import { StrictAssert } from "node:assert";
  export { AssertionError } from "node:assert";
  export type { AssertionErrorOptions, AssertPredicate, Assert, StrictAssert } from "node:assert";

  const strict: StrictAssert;
  export default strict;

  export const ok: StrictAssert["ok"];
  export const fail: StrictAssert["fail"];
  export const equal: StrictAssert["equal"];
  export const notEqual: StrictAssert["notEqual"];
  export const deepEqual: StrictAssert["deepEqual"];
  export const notDeepEqual: StrictAssert["notDeepEqual"];
  export const strictEqual: StrictAssert["strictEqual"];
  export const notStrictEqual: StrictAssert["notStrictEqual"];
  export const deepStrictEqual: StrictAssert["deepStrictEqual"];
  export const notDeepStrictEqual: StrictAssert["notDeepStrictEqual"];
  export const partialDeepStrictEqual: StrictAssert["partialDeepStrictEqual"];
  export const throws: StrictAssert["throws"];
  export const doesNotThrow: StrictAssert["doesNotThrow"];
  export const rejects: StrictAssert["rejects"];
  export const doesNotReject: StrictAssert["doesNotReject"];
  export const ifError: StrictAssert["ifError"];
  export const match: StrictAssert["match"];
  export const doesNotMatch: StrictAssert["doesNotMatch"];
  export { strict };
}

declare module "assert/strict" {
  export * from "node:assert/strict";
  export { default } from "node:assert/strict";
}

// ---------------------------------------------------------------------------
// node:timers
// ---------------------------------------------------------------------------

declare module "node:timers/promises" {
  export interface TimerOptions extends NodeJS.Abortable {
    /** Whether the pending timer keeps the event loop alive. Defaults to true. */
    ref?: boolean | undefined;
  }

  export function setTimeout<T = void>(delay?: number, value?: T, options?: TimerOptions): Promise<T>;
  export function setImmediate<T = void>(value?: T, options?: TimerOptions): Promise<T>;
  export function setInterval<T = void>(delay?: number, value?: T, options?: TimerOptions): AsyncIterableIterator<T>;

  export interface Scheduler {
    wait(delay: number, options?: TimerOptions): Promise<void>;
    yield(): Promise<void>;
  }
  export const scheduler: Scheduler;

  const promises: {
    setTimeout: typeof setTimeout;
    setImmediate: typeof setImmediate;
    setInterval: typeof setInterval;
    scheduler: Scheduler;
  };
  export default promises;
}

declare module "timers/promises" {
  export * from "node:timers/promises";
  export { default } from "node:timers/promises";
}

declare module "node:timers" {
  import promises_ from "node:timers/promises";

  export function setTimeout<TArgs extends any[]>(
    callback: (...args: TArgs) => void,
    delay?: number,
    ...args: TArgs
  ): NodeJS.Timeout;
  export function clearTimeout(timeout: NodeJS.Timeout | string | number | undefined): void;
  export function setInterval<TArgs extends any[]>(
    callback: (...args: TArgs) => void,
    delay?: number,
    ...args: TArgs
  ): NodeJS.Timeout;
  export function clearInterval(timeout: NodeJS.Timeout | string | number | undefined): void;
  export function setImmediate<TArgs extends unknown[]>(
    callback: (...args: TArgs) => void,
    ...args: TArgs
  ): NodeJS.Immediate;
  export function clearImmediate(immediate: NodeJS.Immediate | undefined): void;
  export const promises: typeof promises_;

  const timers: {
    setTimeout: typeof setTimeout;
    clearTimeout: typeof clearTimeout;
    setInterval: typeof setInterval;
    clearInterval: typeof clearInterval;
    setImmediate: typeof setImmediate;
    clearImmediate: typeof clearImmediate;
    promises: typeof promises_;
  };
  export default timers;
}

declare module "timers" {
  export * from "node:timers";
  export { default } from "node:timers";
}

// ---------------------------------------------------------------------------
// node:process
// ---------------------------------------------------------------------------

declare module "node:process" {
  const process_: NodeJS.Process;
  export default process_;
  export { process_ as process };

  export const argv: NodeJS.Process["argv"];
  export const argv0: NodeJS.Process["argv0"];
  export const execArgv: NodeJS.Process["execArgv"];
  export const execPath: NodeJS.Process["execPath"];
  export const env: NodeJS.Process["env"];
  export const pid: NodeJS.Process["pid"];
  export const ppid: NodeJS.Process["ppid"];
  export const platform: NodeJS.Process["platform"];
  export const arch: NodeJS.Process["arch"];
  export const version: NodeJS.Process["version"];
  export const versions: NodeJS.Process["versions"];
  export const release: NodeJS.Process["release"];
  export const features: NodeJS.Process["features"];
  export const config: NodeJS.Process["config"];
  export const stdout: NodeJS.Process["stdout"];
  export const stderr: NodeJS.Process["stderr"];
  export const stdin: NodeJS.Process["stdin"];
  export const hrtime: NodeJS.Process["hrtime"];
  export const memoryUsage: NodeJS.Process["memoryUsage"];
  export const cwd: NodeJS.Process["cwd"];
  export const chdir: NodeJS.Process["chdir"];
  export const exit: NodeJS.Process["exit"];
  export const abort: NodeJS.Process["abort"];
  export const kill: NodeJS.Process["kill"];
  export const nextTick: NodeJS.Process["nextTick"];
  export const uptime: NodeJS.Process["uptime"];
  export const cpuUsage: NodeJS.Process["cpuUsage"];
  export const umask: NodeJS.Process["umask"];
  export const emitWarning: NodeJS.Process["emitWarning"];
  export const on: NodeJS.Process["on"];
  export const once: NodeJS.Process["once"];
  export const off: NodeJS.Process["off"];
  export const addListener: NodeJS.Process["addListener"];
  export const removeListener: NodeJS.Process["removeListener"];
  export const removeAllListeners: NodeJS.Process["removeAllListeners"];
  export const emit: NodeJS.Process["emit"];
  export const listeners: NodeJS.Process["listeners"];
  export const listenerCount: NodeJS.Process["listenerCount"];
}

declare module "process" {
  export * from "node:process";
  export { default } from "node:process";
}
