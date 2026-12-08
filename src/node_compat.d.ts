// Ambient declarations for Offscript's Node.js compatibility layer
// Milestone 1: Buffer, process, setImmediate and the node:buffer, events,
// path, url, querystring, string_decoder, assert, timers and process modules.
// Milestone 2: node:crypto, zlib, util, util/types, async_hooks and
// diagnostics_channel.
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

// ===========================================================================
// Milestone 2
// ===========================================================================
//
// Each default export is the module object (Node.js `module.exports`), so it
// is typed from the module's own named exports.

// ---------------------------------------------------------------------------
// node:crypto
// ---------------------------------------------------------------------------

declare module "node:crypto" {
  export type BinaryLike = string | NodeJS.ArrayBufferView;
  export type BinaryToTextEncoding = "base64" | "base64url" | "hex" | "binary";
  export type CharacterEncoding = "utf8" | "utf-8" | "utf16le" | "utf-16le" | "latin1";
  export type LegacyCharacterEncoding = "ascii" | "binary" | "ucs2" | "ucs-2";
  export type Encoding = BinaryToTextEncoding | CharacterEncoding | LegacyCharacterEncoding;
  export type KeyObjectType = "secret" | "public" | "private";
  export type KeyType = "rsa" | "rsa-pss" | "dsa" | "ec" | "ed25519" | "ed448" | "x25519" | "x448";
  export type KeyFormat = "pem" | "der" | "jwk";
  export type KeyLike = string | Buffer | KeyObject;
  export type CipherKey = BinaryLike | KeyObject;
  export type DSAEncoding = "der" | "ieee-p1363";
  export type UUID = `${string}-${string}-${string}-${string}-${string}`;

  // Hashes and MACs -----------------------------------------------------

  export interface HashOptions {
    /** Output length in bytes, for XOF hashes such as "shake256". */
    outputLength?: number | undefined;
  }

  /** Created by `createHash`; also a duplex stream of the digest. */
  export class Hash {
    private constructor();
    copy(options?: HashOptions): Hash;
    update(data: BinaryLike): Hash;
    update(data: string, inputEncoding: Encoding): Hash;
    digest(): Buffer<ArrayBuffer>;
    digest(encoding: BinaryToTextEncoding): string;
  }
  export interface Hash extends NodeJS.ReadWriteStream {}

  /** Created by `createHmac`; also a duplex stream of the digest. */
  export class Hmac {
    private constructor();
    update(data: BinaryLike): Hmac;
    update(data: string, inputEncoding: Encoding): Hmac;
    digest(): Buffer<ArrayBuffer>;
    digest(encoding: BinaryToTextEncoding): string;
  }
  export interface Hmac extends NodeJS.ReadWriteStream {}

  export function createHash(algorithm: string, options?: HashOptions): Hash;
  export function createHmac(algorithm: string, key: BinaryLike | KeyObject, options?: HashOptions): Hmac;
  /** One-shot digest; faster than `createHash` for small inputs. */
  export function hash(algorithm: string, data: BinaryLike, outputEncoding?: BinaryToTextEncoding): string;
  export function hash(algorithm: string, data: BinaryLike, outputEncoding: "buffer"): Buffer<ArrayBuffer>;
  export function getHashes(): string[];

  // Ciphers -------------------------------------------------------------

  export type CipherGCMTypes = "aes-128-gcm" | "aes-192-gcm" | "aes-256-gcm";
  export type CipherChaCha20Poly1305Types = "chacha20-poly1305";

  export interface CipherOptions {
    /** The authentication tag length in bytes, for AEAD modes. */
    authTagLength?: number | undefined;
  }
  export interface CipherGCMOptions extends CipherOptions {}
  export interface CipherChaCha20Poly1305Options extends CipherOptions {}

  export interface Cipher extends NodeJS.ReadWriteStream {
    update(data: BinaryLike): Buffer<ArrayBuffer>;
    update(data: string, inputEncoding: Encoding): Buffer<ArrayBuffer>;
    update(data: NodeJS.ArrayBufferView, inputEncoding: undefined, outputEncoding: Encoding): string;
    update(data: string, inputEncoding: Encoding | undefined, outputEncoding: Encoding): string;
    final(): Buffer<ArrayBuffer>;
    final(outputEncoding: BufferEncoding): string;
    setAutoPadding(autoPadding?: boolean): this;
  }

  export interface CipherGCM extends Cipher {
    setAAD(buffer: NodeJS.ArrayBufferView, options?: { plaintextLength: number }): this;
    getAuthTag(): Buffer<ArrayBuffer>;
  }

  export interface CipherChaCha20Poly1305 extends Cipher {
    setAAD(buffer: NodeJS.ArrayBufferView, options: { plaintextLength: number }): this;
    getAuthTag(): Buffer<ArrayBuffer>;
  }

  export interface Decipher extends NodeJS.ReadWriteStream {
    update(data: NodeJS.ArrayBufferView): Buffer<ArrayBuffer>;
    update(data: string, inputEncoding: Encoding): Buffer<ArrayBuffer>;
    update(data: NodeJS.ArrayBufferView, inputEncoding: undefined, outputEncoding: Encoding): string;
    update(data: string, inputEncoding: Encoding | undefined, outputEncoding: Encoding): string;
    final(): Buffer<ArrayBuffer>;
    final(outputEncoding: BufferEncoding): string;
    setAutoPadding(autoPadding?: boolean): this;
  }

  export interface DecipherGCM extends Decipher {
    setAuthTag(buffer: NodeJS.ArrayBufferView): this;
    setAAD(buffer: NodeJS.ArrayBufferView, options?: { plaintextLength: number }): this;
  }

  export interface DecipherChaCha20Poly1305 extends Decipher {
    setAuthTag(buffer: NodeJS.ArrayBufferView): this;
    setAAD(buffer: NodeJS.ArrayBufferView, options: { plaintextLength: number }): this;
  }

  /** Created by `createCipheriv`, not with `new`. */
  export class Cipheriv {
    private constructor();
  }
  export interface Cipheriv extends Cipher {}

  /** Created by `createDecipheriv`, not with `new`. */
  export class Decipheriv {
    private constructor();
  }
  export interface Decipheriv extends Decipher {}

  export function createCipheriv(
    algorithm: CipherGCMTypes,
    key: CipherKey,
    iv: BinaryLike,
    options?: CipherGCMOptions,
  ): CipherGCM;
  export function createCipheriv(
    algorithm: CipherChaCha20Poly1305Types,
    key: CipherKey,
    iv: BinaryLike,
    options?: CipherChaCha20Poly1305Options,
  ): CipherChaCha20Poly1305;
  export function createCipheriv(
    algorithm: string,
    key: CipherKey,
    iv: BinaryLike | null,
    options?: CipherOptions,
  ): Cipheriv;
  export function createDecipheriv(
    algorithm: CipherGCMTypes,
    key: CipherKey,
    iv: BinaryLike,
    options?: CipherGCMOptions,
  ): DecipherGCM;
  export function createDecipheriv(
    algorithm: CipherChaCha20Poly1305Types,
    key: CipherKey,
    iv: BinaryLike,
    options?: CipherChaCha20Poly1305Options,
  ): DecipherChaCha20Poly1305;
  export function createDecipheriv(
    algorithm: string,
    key: CipherKey,
    iv: BinaryLike | null,
    options?: CipherOptions,
  ): Decipheriv;
  export function getCiphers(): string[];
  export function getCurves(): string[];

  // Keys ----------------------------------------------------------------

  export interface JsonWebKey {
    kty?: string | undefined;
    use?: string | undefined;
    key_ops?: string[] | undefined;
    alg?: string | undefined;
    ext?: boolean | undefined;
    crv?: string | undefined;
    d?: string | undefined;
    dp?: string | undefined;
    dq?: string | undefined;
    e?: string | undefined;
    k?: string | undefined;
    n?: string | undefined;
    p?: string | undefined;
    q?: string | undefined;
    qi?: string | undefined;
    x?: string | undefined;
    y?: string | undefined;
    [key: string]: unknown;
  }

  export interface AsymmetricKeyDetails {
    modulusLength?: number | undefined;
    publicExponent?: bigint | undefined;
    hashAlgorithm?: string | undefined;
    mgf1HashAlgorithm?: string | undefined;
    saltLength?: number | undefined;
    divisorLength?: number | undefined;
    namedCurve?: string | undefined;
  }

  export interface KeyExportOptions<T extends "pem" | "der"> {
    type: "pkcs1" | "spki" | "pkcs8" | "sec1";
    format: T;
    cipher?: string | undefined;
    passphrase?: string | Buffer | undefined;
  }

  export interface JwkKeyExportOptions {
    format: "jwk";
  }

  export interface PrivateKeyInput {
    key: string | Buffer;
    format?: KeyFormat | undefined;
    type?: "pkcs1" | "pkcs8" | "sec1" | undefined;
    passphrase?: string | Buffer | undefined;
    encoding?: BufferEncoding | undefined;
  }

  export interface PublicKeyInput {
    key: string | Buffer;
    format?: KeyFormat | undefined;
    type?: "pkcs1" | "spki" | undefined;
    encoding?: BufferEncoding | undefined;
  }

  export interface JsonWebKeyInput {
    key: JsonWebKey;
    format: "jwk";
  }

  /** A secret, public or private key. Created by the `create*Key` and `generateKey*` functions. */
  export class KeyObject {
    private constructor();
    static from(key: webcrypto.CryptoKey): KeyObject;
    readonly type: KeyObjectType;
    /** Set for asymmetric keys. */
    readonly asymmetricKeyType?: KeyType | undefined;
    readonly asymmetricKeyDetails?: AsymmetricKeyDetails | undefined;
    /** The key size in bytes, for secret keys. */
    readonly symmetricKeySize?: number | undefined;
    export(options: KeyExportOptions<"pem">): string | Buffer<ArrayBuffer>;
    export(options?: KeyExportOptions<"der">): Buffer<ArrayBuffer>;
    export(options?: JwkKeyExportOptions): JsonWebKey;
    equals(otherKeyObject: KeyObject): boolean;
    toCryptoKey(
      algorithm: webcrypto.AlgorithmIdentifier,
      extractable: boolean,
      keyUsages: readonly webcrypto.KeyUsage[],
    ): webcrypto.CryptoKey;
  }

  export interface SecretKeyObject extends KeyObject {
    readonly type: "secret";
    readonly symmetricKeySize: number;
  }

  export interface PublicKeyObject extends KeyObject {
    readonly type: "public";
    readonly asymmetricKeyType: KeyType;
    readonly asymmetricKeyDetails: AsymmetricKeyDetails;
  }

  export interface PrivateKeyObject extends KeyObject {
    readonly type: "private";
    readonly asymmetricKeyType: KeyType;
    readonly asymmetricKeyDetails: AsymmetricKeyDetails;
  }

  export function createSecretKey(key: NodeJS.ArrayBufferView): SecretKeyObject;
  export function createSecretKey(key: string, encoding: BufferEncoding): SecretKeyObject;
  export function createPublicKey(key: PublicKeyInput | string | Buffer | KeyObject | JsonWebKeyInput): PublicKeyObject;
  export function createPrivateKey(key: PrivateKeyInput | string | Buffer | JsonWebKeyInput): PrivateKeyObject;

  export interface RSAKeyPairOptions {
    /** Key size in bits. */
    modulusLength: number;
    /** Defaults to 0x10001. */
    publicExponent?: number | undefined;
  }

  export interface RSAPSSKeyPairOptions extends RSAKeyPairOptions {
    hashAlgorithm?: string | undefined;
    mgf1HashAlgorithm?: string | undefined;
    saltLength?: number | undefined;
  }

  export interface DSAKeyPairOptions {
    modulusLength: number;
    divisorLength?: number | undefined;
  }

  export interface ECKeyPairOptions {
    namedCurve: string;
    paramEncoding?: "explicit" | "named" | undefined;
  }

  export interface ED25519KeyPairOptions {}
  export interface ED448KeyPairOptions {}
  export interface X25519KeyPairOptions {}
  export interface X448KeyPairOptions {}

  /** The options of each `generateKeyPair` key type. */
  export interface KeyPairOptions {
    rsa: RSAKeyPairOptions;
    "rsa-pss": RSAPSSKeyPairOptions;
    dsa: DSAKeyPairOptions;
    ec: ECKeyPairOptions;
    ed25519: ED25519KeyPairOptions;
    ed448: ED448KeyPairOptions;
    x25519: X25519KeyPairOptions;
    x448: X448KeyPairOptions;
  }

  /** Key types that take no required `generateKeyPair` options. */
  export type OptionlessKeyType = "ed25519" | "ed448" | "x25519" | "x448";

  export interface KeyPairEncodingOptions<PubF extends KeyFormat, PrivF extends KeyFormat> {
    publicKeyEncoding: {
      type?: "pkcs1" | "spki" | undefined;
      format: PubF;
    };
    privateKeyEncoding: {
      type?: "pkcs1" | "pkcs8" | "sec1" | undefined;
      format: PrivF;
      cipher?: string | undefined;
      passphrase?: string | Buffer | undefined;
    };
  }

  /** An encoded key: PEM text, DER bytes or a JWK object. */
  export type EncodedKey<F extends KeyFormat> = F extends "pem" ? string : F extends "jwk" ? JsonWebKey : Buffer<ArrayBuffer>;

  export interface KeyPairKeyObjectResult {
    publicKey: PublicKeyObject;
    privateKey: PrivateKeyObject;
  }

  export interface KeyPairEncodedResult<PubF extends KeyFormat, PrivF extends KeyFormat> {
    publicKey: EncodedKey<PubF>;
    privateKey: EncodedKey<PrivF>;
  }

  export function generateKeyPairSync<T extends KeyType, PubF extends KeyFormat, PrivF extends KeyFormat>(
    type: T,
    options: KeyPairOptions[T] & KeyPairEncodingOptions<PubF, PrivF>,
  ): KeyPairEncodedResult<PubF, PrivF>;
  export function generateKeyPairSync<T extends KeyType>(type: T, options: KeyPairOptions[T]): KeyPairKeyObjectResult;
  export function generateKeyPairSync(type: OptionlessKeyType): KeyPairKeyObjectResult;

  export function generateKeyPair<T extends KeyType, PubF extends KeyFormat, PrivF extends KeyFormat>(
    type: T,
    options: KeyPairOptions[T] & KeyPairEncodingOptions<PubF, PrivF>,
    callback: (err: Error | null, publicKey: EncodedKey<PubF>, privateKey: EncodedKey<PrivF>) => void,
  ): void;
  export function generateKeyPair<T extends KeyType>(
    type: T,
    options: KeyPairOptions[T],
    callback: (err: Error | null, publicKey: PublicKeyObject, privateKey: PrivateKeyObject) => void,
  ): void;

  export interface SecretKeyGenerationOptions {
    /** Key length in bits. */
    length: number;
  }

  export function generateKeySync(type: "hmac" | "aes", options: SecretKeyGenerationOptions): SecretKeyObject;
  export function generateKey(
    type: "hmac" | "aes",
    options: SecretKeyGenerationOptions,
    callback: (err: Error | null, key: SecretKeyObject) => void,
  ): void;

  // Signatures ----------------------------------------------------------

  export interface SigningOptions {
    /** An RSA padding constant, such as `constants.RSA_PKCS1_PSS_PADDING`. */
    padding?: number | undefined;
    saltLength?: number | undefined;
    dsaEncoding?: DSAEncoding | undefined;
  }

  export interface SignPrivateKeyInput extends PrivateKeyInput, SigningOptions {}
  export interface SignKeyObjectInput extends SigningOptions {
    key: KeyObject;
  }
  export interface SignJsonWebKeyInput extends JsonWebKeyInput, SigningOptions {}
  export interface VerifyPublicKeyInput extends PublicKeyInput, SigningOptions {}
  export interface VerifyKeyObjectInput extends SigningOptions {
    key: KeyObject;
  }
  export interface VerifyJsonWebKeyInput extends JsonWebKeyInput, SigningOptions {}

  export type SignKey = KeyLike | SignKeyObjectInput | SignPrivateKeyInput | SignJsonWebKeyInput;
  export type VerifyKey = KeyLike | VerifyKeyObjectInput | VerifyPublicKeyInput | VerifyJsonWebKeyInput;

  /** Created by `createSign`; also a writable stream of the signed data. */
  export class Sign {
    private constructor();
    update(data: BinaryLike): this;
    update(data: string, inputEncoding: Encoding): this;
    sign(privateKey: SignKey): Buffer<ArrayBuffer>;
    sign(privateKey: SignKey, outputFormat: BinaryToTextEncoding): string;
  }
  export interface Sign extends NodeJS.WritableStream {}

  /** Created by `createVerify`; also a writable stream of the signed data. */
  export class Verify {
    private constructor();
    update(data: BinaryLike): this;
    update(data: string, inputEncoding: Encoding): this;
    verify(object: VerifyKey, signature: NodeJS.ArrayBufferView): boolean;
    verify(object: VerifyKey, signature: string, signatureEncoding?: BinaryToTextEncoding): boolean;
  }
  export interface Verify extends NodeJS.WritableStream {}

  export function createSign(algorithm: string): Sign;
  export function createVerify(algorithm: string): Verify;
  /** One-shot signature; `algorithm` is null or undefined for Ed25519 and Ed448. */
  export function sign(algorithm: string | null | undefined, data: NodeJS.ArrayBufferView, key: SignKey): Buffer<ArrayBuffer>;
  export function sign(
    algorithm: string | null | undefined,
    data: NodeJS.ArrayBufferView,
    key: SignKey,
    callback: (error: Error | null, data: Buffer<ArrayBuffer>) => void,
  ): void;
  export function verify(
    algorithm: string | null | undefined,
    data: NodeJS.ArrayBufferView,
    key: VerifyKey,
    signature: NodeJS.ArrayBufferView,
  ): boolean;
  export function verify(
    algorithm: string | null | undefined,
    data: NodeJS.ArrayBufferView,
    key: VerifyKey,
    signature: NodeJS.ArrayBufferView,
    callback: (error: Error | null, result: boolean) => void,
  ): void;

  // Key derivation ------------------------------------------------------

  export function pbkdf2(
    password: BinaryLike,
    salt: BinaryLike,
    iterations: number,
    keylen: number,
    digest: string,
    callback: (err: Error | null, derivedKey: Buffer<ArrayBuffer>) => void,
  ): void;
  export function pbkdf2Sync(
    password: BinaryLike,
    salt: BinaryLike,
    iterations: number,
    keylen: number,
    digest: string,
  ): Buffer<ArrayBuffer>;

  export interface ScryptOptions {
    cost?: number | undefined;
    blockSize?: number | undefined;
    parallelization?: number | undefined;
    N?: number | undefined;
    r?: number | undefined;
    p?: number | undefined;
    maxmem?: number | undefined;
  }

  export function scrypt(
    password: BinaryLike,
    salt: BinaryLike,
    keylen: number,
    callback: (err: Error | null, derivedKey: Buffer<ArrayBuffer>) => void,
  ): void;
  export function scrypt(
    password: BinaryLike,
    salt: BinaryLike,
    keylen: number,
    options: ScryptOptions,
    callback: (err: Error | null, derivedKey: Buffer<ArrayBuffer>) => void,
  ): void;
  export function scryptSync(password: BinaryLike, salt: BinaryLike, keylen: number, options?: ScryptOptions): Buffer<ArrayBuffer>;

  export function hkdf(
    digest: string,
    ikm: BinaryLike | KeyObject,
    salt: BinaryLike,
    info: BinaryLike,
    keylen: number,
    callback: (err: Error | null, derivedKey: ArrayBuffer) => void,
  ): void;
  export function hkdfSync(
    digest: string,
    ikm: BinaryLike | KeyObject,
    salt: BinaryLike,
    info: BinaryLike,
    keylen: number,
  ): ArrayBuffer;

  // Randomness ----------------------------------------------------------

  export function randomBytes(size: number): Buffer<ArrayBuffer>;
  export function randomBytes(size: number, callback: (err: Error | null, buf: Buffer<ArrayBuffer>) => void): void;
  export function randomFillSync<T extends NodeJS.ArrayBufferView | ArrayBuffer>(buffer: T, offset?: number, size?: number): T;
  export function randomFill<T extends NodeJS.ArrayBufferView | ArrayBuffer>(
    buffer: T,
    callback: (err: Error | null, buf: T) => void,
  ): void;
  export function randomFill<T extends NodeJS.ArrayBufferView | ArrayBuffer>(
    buffer: T,
    offset: number,
    callback: (err: Error | null, buf: T) => void,
  ): void;
  export function randomFill<T extends NodeJS.ArrayBufferView | ArrayBuffer>(
    buffer: T,
    offset: number,
    size: number,
    callback: (err: Error | null, buf: T) => void,
  ): void;

  export interface RandomUUIDOptions {
    disableEntropyCache?: boolean | undefined;
  }

  export function randomUUID(options?: RandomUUIDOptions): UUID;
  /** A uniformly distributed integer in [min, max); `min` defaults to 0. */
  export function randomInt(max: number): number;
  export function randomInt(min: number, max: number): number;
  export function randomInt(max: number, callback: (err: Error | null, value: number) => void): void;
  export function randomInt(min: number, max: number, callback: (err: Error | null, value: number) => void): void;
  export function getRandomValues<T extends webcrypto.IntegerTypedArray>(typedArray: T): T;
  /** Constant-time comparison of two views of equal byte length. */
  export function timingSafeEqual(a: NodeJS.ArrayBufferView, b: NodeJS.ArrayBufferView): boolean;

  export const constants: {
    readonly RSA_PKCS1_PADDING: number;
    readonly RSA_NO_PADDING: number;
    readonly RSA_PKCS1_OAEP_PADDING: number;
    readonly RSA_X931_PADDING: number;
    readonly RSA_PKCS1_PSS_PADDING: number;
    readonly RSA_PSS_SALTLEN_DIGEST: number;
    readonly RSA_PSS_SALTLEN_MAX_SIGN: number;
    readonly RSA_PSS_SALTLEN_AUTO: number;
    readonly POINT_CONVERSION_COMPRESSED: number;
    readonly POINT_CONVERSION_UNCOMPRESSED: number;
    readonly POINT_CONVERSION_HYBRID: number;
    readonly defaultCoreCipherList: string;
    readonly defaultCipherList: string;
  };

  // Web Crypto ----------------------------------------------------------

  export const webcrypto: webcrypto.Crypto;
  export const subtle: webcrypto.SubtleCrypto;

  export namespace webcrypto {
    type BufferSource = ArrayBufferView | ArrayBuffer;
    type IntegerTypedArray =
      | Int8Array
      | Int16Array
      | Int32Array
      | Uint8Array
      | Uint8ClampedArray
      | Uint16Array
      | Uint32Array
      | BigInt64Array
      | BigUint64Array;
    type KeyFormat = "jwk" | "pkcs8" | "raw" | "spki";
    type KeyType = "private" | "public" | "secret";
    type KeyUsage = "decrypt" | "deriveBits" | "deriveKey" | "encrypt" | "sign" | "unwrapKey" | "verify" | "wrapKey";
    type NamedCurve = string;
    type HashAlgorithmIdentifier = AlgorithmIdentifier;
    type AlgorithmIdentifier = Algorithm | string;

    interface Algorithm {
      name: string;
    }

    interface KeyAlgorithm {
      name: string;
    }

    interface CryptoKey {
      readonly algorithm: KeyAlgorithm;
      readonly extractable: boolean;
      readonly type: KeyType;
      readonly usages: KeyUsage[];
    }

    interface CryptoKeyPair {
      privateKey: CryptoKey;
      publicKey: CryptoKey;
    }

    interface RsaOtherPrimesInfo {
      d?: string | undefined;
      r?: string | undefined;
      t?: string | undefined;
    }

    interface JsonWebKey {
      alg?: string | undefined;
      crv?: string | undefined;
      d?: string | undefined;
      dp?: string | undefined;
      dq?: string | undefined;
      e?: string | undefined;
      ext?: boolean | undefined;
      k?: string | undefined;
      key_ops?: string[] | undefined;
      kty?: string | undefined;
      n?: string | undefined;
      oth?: RsaOtherPrimesInfo[] | undefined;
      p?: string | undefined;
      q?: string | undefined;
      qi?: string | undefined;
      use?: string | undefined;
      x?: string | undefined;
      y?: string | undefined;
    }

    interface AesKeyGenParams extends Algorithm {
      length: number;
    }
    interface AesCbcParams extends Algorithm {
      iv: BufferSource;
    }
    interface AesCtrParams extends Algorithm {
      counter: BufferSource;
      length: number;
    }
    interface AesGcmParams extends Algorithm {
      iv: BufferSource;
      additionalData?: BufferSource | undefined;
      tagLength?: number | undefined;
    }
    interface AesDerivedKeyParams extends Algorithm {
      length: number;
    }
    interface HmacKeyGenParams extends Algorithm {
      hash: HashAlgorithmIdentifier;
      length?: number | undefined;
    }
    interface HmacImportParams extends Algorithm {
      hash: HashAlgorithmIdentifier;
      length?: number | undefined;
    }
    interface RsaKeyGenParams extends Algorithm {
      modulusLength: number;
      publicExponent: Uint8Array;
    }
    interface RsaHashedKeyGenParams extends RsaKeyGenParams {
      hash: HashAlgorithmIdentifier;
    }
    interface RsaHashedImportParams extends Algorithm {
      hash: HashAlgorithmIdentifier;
    }
    interface RsaOaepParams extends Algorithm {
      label?: BufferSource | undefined;
    }
    interface RsaPssParams extends Algorithm {
      saltLength: number;
    }
    interface EcKeyGenParams extends Algorithm {
      namedCurve: NamedCurve;
    }
    interface EcKeyImportParams extends Algorithm {
      namedCurve: NamedCurve;
    }
    interface EcdsaParams extends Algorithm {
      hash: HashAlgorithmIdentifier;
    }
    interface EcdhKeyDeriveParams extends Algorithm {
      public: CryptoKey;
    }
    interface HkdfParams extends Algorithm {
      hash: HashAlgorithmIdentifier;
      info: BufferSource;
      salt: BufferSource;
    }
    interface Pbkdf2Params extends Algorithm {
      hash: HashAlgorithmIdentifier;
      iterations: number;
      salt: BufferSource;
    }

    interface SubtleCrypto {
      decrypt(
        algorithm: AlgorithmIdentifier | RsaOaepParams | AesCtrParams | AesCbcParams | AesGcmParams,
        key: CryptoKey,
        data: BufferSource,
      ): Promise<ArrayBuffer>;
      deriveBits(
        algorithm: AlgorithmIdentifier | EcdhKeyDeriveParams | HkdfParams | Pbkdf2Params,
        baseKey: CryptoKey,
        length?: number | null,
      ): Promise<ArrayBuffer>;
      deriveKey(
        algorithm: AlgorithmIdentifier | EcdhKeyDeriveParams | HkdfParams | Pbkdf2Params,
        baseKey: CryptoKey,
        derivedKeyAlgorithm: AlgorithmIdentifier | AesDerivedKeyParams | HmacImportParams | HkdfParams | Pbkdf2Params,
        extractable: boolean,
        keyUsages: readonly KeyUsage[],
      ): Promise<CryptoKey>;
      digest(algorithm: AlgorithmIdentifier, data: BufferSource): Promise<ArrayBuffer>;
      encrypt(
        algorithm: AlgorithmIdentifier | RsaOaepParams | AesCtrParams | AesCbcParams | AesGcmParams,
        key: CryptoKey,
        data: BufferSource,
      ): Promise<ArrayBuffer>;
      exportKey(format: "jwk", key: CryptoKey): Promise<JsonWebKey>;
      exportKey(format: Exclude<KeyFormat, "jwk">, key: CryptoKey): Promise<ArrayBuffer>;
      generateKey(
        algorithm: RsaHashedKeyGenParams | EcKeyGenParams,
        extractable: boolean,
        keyUsages: readonly KeyUsage[],
      ): Promise<CryptoKeyPair>;
      generateKey(
        algorithm: AesKeyGenParams | HmacKeyGenParams | Pbkdf2Params,
        extractable: boolean,
        keyUsages: readonly KeyUsage[],
      ): Promise<CryptoKey>;
      generateKey(
        algorithm: AlgorithmIdentifier,
        extractable: boolean,
        keyUsages: readonly KeyUsage[],
      ): Promise<CryptoKeyPair | CryptoKey>;
      importKey(
        format: "jwk",
        keyData: JsonWebKey,
        algorithm: AlgorithmIdentifier | RsaHashedImportParams | EcKeyImportParams | HmacImportParams | AesKeyGenParams,
        extractable: boolean,
        keyUsages: readonly KeyUsage[],
      ): Promise<CryptoKey>;
      importKey(
        format: Exclude<KeyFormat, "jwk">,
        keyData: BufferSource,
        algorithm: AlgorithmIdentifier | RsaHashedImportParams | EcKeyImportParams | HmacImportParams | AesKeyGenParams,
        extractable: boolean,
        keyUsages: readonly KeyUsage[],
      ): Promise<CryptoKey>;
      sign(algorithm: AlgorithmIdentifier | RsaPssParams | EcdsaParams, key: CryptoKey, data: BufferSource): Promise<ArrayBuffer>;
      unwrapKey(
        format: KeyFormat,
        wrappedKey: BufferSource,
        unwrappingKey: CryptoKey,
        unwrapAlgorithm: AlgorithmIdentifier | RsaOaepParams | AesCtrParams | AesCbcParams | AesGcmParams,
        unwrappedKeyAlgorithm:
          | AlgorithmIdentifier
          | RsaHashedImportParams
          | EcKeyImportParams
          | HmacImportParams
          | AesKeyGenParams,
        extractable: boolean,
        keyUsages: readonly KeyUsage[],
      ): Promise<CryptoKey>;
      verify(
        algorithm: AlgorithmIdentifier | RsaPssParams | EcdsaParams,
        key: CryptoKey,
        signature: BufferSource,
        data: BufferSource,
      ): Promise<boolean>;
      wrapKey(
        format: KeyFormat,
        key: CryptoKey,
        wrappingKey: CryptoKey,
        wrapAlgorithm: AlgorithmIdentifier | RsaOaepParams | AesCtrParams | AesCbcParams | AesGcmParams,
      ): Promise<ArrayBuffer>;
    }

    interface Crypto {
      readonly subtle: SubtleCrypto;
      getRandomValues<T extends IntegerTypedArray>(typedArray: T): T;
      randomUUID(): UUID;
    }
  }

  const crypto: Omit<typeof import("node:crypto"), "default">;
  export default crypto;
}

declare module "crypto" {
  export * from "node:crypto";
  export { default } from "node:crypto";
}

// ---------------------------------------------------------------------------
// node:zlib
// ---------------------------------------------------------------------------

declare module "node:zlib" {
  export type InputType = string | ArrayBuffer | NodeJS.ArrayBufferView;
  export type CompressCallback = (error: Error | null, result: Buffer<ArrayBuffer>) => void;

  export interface ZlibOptions {
    /** Defaults to `constants.Z_NO_FLUSH`. */
    flush?: number | undefined;
    /** Defaults to `constants.Z_FINISH`. */
    finishFlush?: number | undefined;
    /** Defaults to 16 KiB. */
    chunkSize?: number | undefined;
    windowBits?: number | undefined;
    /** Compression level, -1 to 9. */
    level?: number | undefined;
    memLevel?: number | undefined;
    strategy?: number | undefined;
    dictionary?: NodeJS.ArrayBufferView | ArrayBuffer | undefined;
    /** Return `{ buffer, engine }` from the convenience functions. */
    info?: boolean | undefined;
    /** Limits the output size of the convenience functions. */
    maxOutputLength?: number | undefined;
  }

  export interface BrotliOptions {
    /** Defaults to `constants.BROTLI_OPERATION_PROCESS`. */
    flush?: number | undefined;
    /** Defaults to `constants.BROTLI_OPERATION_FINISH`. */
    finishFlush?: number | undefined;
    /** Defaults to 16 KiB. */
    chunkSize?: number | undefined;
    /** Brotli parameters keyed by `constants.BROTLI_PARAM_*`. */
    params?: { [key: number]: boolean | number } | undefined;
    maxOutputLength?: number | undefined;
  }

  export interface Zlib {
    readonly bytesWritten: number;
    shell?: boolean | string | undefined;
    close(callback?: () => void): void;
    flush(kind?: number, callback?: () => void): void;
    flush(callback?: () => void): void;
  }

  export interface ZlibParams {
    params(level: number, strategy: number, callback: () => void): void;
  }

  export interface ZlibReset {
    reset(): void;
  }

  /** Transform streams created by the `create*` functions. */
  export interface BrotliCompress extends NodeJS.ReadWriteStream, Zlib {}
  export interface BrotliDecompress extends NodeJS.ReadWriteStream, Zlib {}
  export interface Gzip extends NodeJS.ReadWriteStream, Zlib, ZlibParams, ZlibReset {}
  export interface Gunzip extends NodeJS.ReadWriteStream, Zlib, ZlibReset {}
  export interface Deflate extends NodeJS.ReadWriteStream, Zlib, ZlibParams, ZlibReset {}
  export interface Inflate extends NodeJS.ReadWriteStream, Zlib, ZlibReset {}
  export interface DeflateRaw extends NodeJS.ReadWriteStream, Zlib, ZlibParams, ZlibReset {}
  export interface InflateRaw extends NodeJS.ReadWriteStream, Zlib, ZlibReset {}
  export interface Unzip extends NodeJS.ReadWriteStream, Zlib, ZlibReset {}

  export function createBrotliCompress(options?: BrotliOptions): BrotliCompress;
  export function createBrotliDecompress(options?: BrotliOptions): BrotliDecompress;
  export function createGzip(options?: ZlibOptions): Gzip;
  export function createGunzip(options?: ZlibOptions): Gunzip;
  export function createDeflate(options?: ZlibOptions): Deflate;
  export function createInflate(options?: ZlibOptions): Inflate;
  export function createDeflateRaw(options?: ZlibOptions): DeflateRaw;
  export function createInflateRaw(options?: ZlibOptions): InflateRaw;
  export function createUnzip(options?: ZlibOptions): Unzip;

  export function brotliCompress(buf: InputType, options: BrotliOptions, callback: CompressCallback): void;
  export function brotliCompress(buf: InputType, callback: CompressCallback): void;
  export function brotliCompressSync(buf: InputType, options?: BrotliOptions): Buffer<ArrayBuffer>;
  export function brotliDecompress(buf: InputType, options: BrotliOptions, callback: CompressCallback): void;
  export function brotliDecompress(buf: InputType, callback: CompressCallback): void;
  export function brotliDecompressSync(buf: InputType, options?: BrotliOptions): Buffer<ArrayBuffer>;
  export function deflate(buf: InputType, callback: CompressCallback): void;
  export function deflate(buf: InputType, options: ZlibOptions, callback: CompressCallback): void;
  export function deflateSync(buf: InputType, options?: ZlibOptions): Buffer<ArrayBuffer>;
  export function deflateRaw(buf: InputType, callback: CompressCallback): void;
  export function deflateRaw(buf: InputType, options: ZlibOptions, callback: CompressCallback): void;
  export function deflateRawSync(buf: InputType, options?: ZlibOptions): Buffer<ArrayBuffer>;
  export function gzip(buf: InputType, callback: CompressCallback): void;
  export function gzip(buf: InputType, options: ZlibOptions, callback: CompressCallback): void;
  export function gzipSync(buf: InputType, options?: ZlibOptions): Buffer<ArrayBuffer>;
  export function gunzip(buf: InputType, callback: CompressCallback): void;
  export function gunzip(buf: InputType, options: ZlibOptions, callback: CompressCallback): void;
  export function gunzipSync(buf: InputType, options?: ZlibOptions): Buffer<ArrayBuffer>;
  export function inflate(buf: InputType, callback: CompressCallback): void;
  export function inflate(buf: InputType, options: ZlibOptions, callback: CompressCallback): void;
  export function inflateSync(buf: InputType, options?: ZlibOptions): Buffer<ArrayBuffer>;
  export function inflateRaw(buf: InputType, callback: CompressCallback): void;
  export function inflateRaw(buf: InputType, options: ZlibOptions, callback: CompressCallback): void;
  export function inflateRawSync(buf: InputType, options?: ZlibOptions): Buffer<ArrayBuffer>;
  /** Detects a gzip or zlib header and inflates either. */
  export function unzip(buf: InputType, callback: CompressCallback): void;
  export function unzip(buf: InputType, options: ZlibOptions, callback: CompressCallback): void;
  export function unzipSync(buf: InputType, options?: ZlibOptions): Buffer<ArrayBuffer>;
  /** The CRC-32 of `data`, continuing from `value` (default 0). */
  export function crc32(data: string | NodeJS.ArrayBufferView, value?: number): number;

  export const constants: {
    // Flush values.
    readonly Z_NO_FLUSH: number;
    readonly Z_PARTIAL_FLUSH: number;
    readonly Z_SYNC_FLUSH: number;
    readonly Z_FULL_FLUSH: number;
    readonly Z_FINISH: number;
    readonly Z_BLOCK: number;
    readonly Z_TREES: number;
    // Return codes.
    readonly Z_OK: number;
    readonly Z_STREAM_END: number;
    readonly Z_NEED_DICT: number;
    readonly Z_ERRNO: number;
    readonly Z_STREAM_ERROR: number;
    readonly Z_DATA_ERROR: number;
    readonly Z_MEM_ERROR: number;
    readonly Z_BUF_ERROR: number;
    readonly Z_VERSION_ERROR: number;
    // Levels and strategies.
    readonly Z_NO_COMPRESSION: number;
    readonly Z_BEST_SPEED: number;
    readonly Z_BEST_COMPRESSION: number;
    readonly Z_DEFAULT_COMPRESSION: number;
    readonly Z_FILTERED: number;
    readonly Z_HUFFMAN_ONLY: number;
    readonly Z_RLE: number;
    readonly Z_FIXED: number;
    readonly Z_DEFAULT_STRATEGY: number;
    readonly ZLIB_VERNUM: number;
    // Modes.
    readonly DEFLATE: number;
    readonly INFLATE: number;
    readonly GZIP: number;
    readonly GUNZIP: number;
    readonly DEFLATERAW: number;
    readonly INFLATERAW: number;
    readonly UNZIP: number;
    readonly BROTLI_DECODE: number;
    readonly BROTLI_ENCODE: number;
    // Limits and defaults.
    readonly Z_MIN_WINDOWBITS: number;
    readonly Z_MAX_WINDOWBITS: number;
    readonly Z_DEFAULT_WINDOWBITS: number;
    readonly Z_MIN_CHUNK: number;
    readonly Z_MAX_CHUNK: number;
    readonly Z_DEFAULT_CHUNK: number;
    readonly Z_MIN_MEMLEVEL: number;
    readonly Z_MAX_MEMLEVEL: number;
    readonly Z_DEFAULT_MEMLEVEL: number;
    readonly Z_MIN_LEVEL: number;
    readonly Z_MAX_LEVEL: number;
    readonly Z_DEFAULT_LEVEL: number;
    // Brotli operations, parameters and modes.
    readonly BROTLI_OPERATION_PROCESS: number;
    readonly BROTLI_OPERATION_FLUSH: number;
    readonly BROTLI_OPERATION_FINISH: number;
    readonly BROTLI_OPERATION_EMIT_METADATA: number;
    readonly BROTLI_PARAM_MODE: number;
    readonly BROTLI_MODE_GENERIC: number;
    readonly BROTLI_MODE_TEXT: number;
    readonly BROTLI_MODE_FONT: number;
    readonly BROTLI_DEFAULT_MODE: number;
    readonly BROTLI_PARAM_QUALITY: number;
    readonly BROTLI_MIN_QUALITY: number;
    readonly BROTLI_MAX_QUALITY: number;
    readonly BROTLI_DEFAULT_QUALITY: number;
    readonly BROTLI_PARAM_LGWIN: number;
    readonly BROTLI_MIN_WINDOW_BITS: number;
    readonly BROTLI_MAX_WINDOW_BITS: number;
    readonly BROTLI_LARGE_MAX_WINDOW_BITS: number;
    readonly BROTLI_DEFAULT_WINDOW: number;
    readonly BROTLI_PARAM_LGBLOCK: number;
    readonly BROTLI_MIN_INPUT_BLOCK_BITS: number;
    readonly BROTLI_MAX_INPUT_BLOCK_BITS: number;
    readonly BROTLI_PARAM_DISABLE_LITERAL_CONTEXT_MODELING: number;
    readonly BROTLI_PARAM_SIZE_HINT: number;
    readonly BROTLI_PARAM_LARGE_WINDOW: number;
    readonly BROTLI_PARAM_NPOSTFIX: number;
    readonly BROTLI_PARAM_NDIRECT: number;
    readonly BROTLI_DECODER_PARAM_DISABLE_RING_BUFFER_REALLOCATION: number;
    readonly BROTLI_DECODER_PARAM_LARGE_WINDOW: number;
    // Brotli decoder results.
    readonly BROTLI_DECODER_RESULT_ERROR: number;
    readonly BROTLI_DECODER_RESULT_SUCCESS: number;
    readonly BROTLI_DECODER_RESULT_NEEDS_MORE_INPUT: number;
    readonly BROTLI_DECODER_RESULT_NEEDS_MORE_OUTPUT: number;
    readonly BROTLI_DECODER_NO_ERROR: number;
    readonly BROTLI_DECODER_SUCCESS: number;
    readonly BROTLI_DECODER_NEEDS_MORE_INPUT: number;
    readonly BROTLI_DECODER_NEEDS_MORE_OUTPUT: number;
  };

  const zlib: Omit<typeof import("node:zlib"), "default">;
  export default zlib;
}

declare module "zlib" {
  export * from "node:zlib";
  export { default } from "node:zlib";
}

// ---------------------------------------------------------------------------
// node:util/types
// ---------------------------------------------------------------------------

declare module "node:util/types" {
  import type { KeyObject, webcrypto } from "node:crypto";

  export function isAnyArrayBuffer(object: unknown): object is ArrayBufferLike;
  export function isArgumentsObject(object: unknown): object is IArguments;
  export function isArrayBuffer(object: unknown): object is ArrayBuffer;
  export function isArrayBufferView(object: unknown): object is NodeJS.ArrayBufferView;
  export function isAsyncFunction(object: unknown): boolean;
  export function isBigInt64Array(value: unknown): value is BigInt64Array;
  export function isBigIntObject(object: unknown): object is BigInt;
  export function isBigUint64Array(value: unknown): value is BigUint64Array;
  export function isBooleanObject(object: unknown): object is Boolean;
  export function isBoxedPrimitive(object: unknown): object is String | Number | BigInt | Boolean | Symbol;
  export function isCryptoKey(object: unknown): object is webcrypto.CryptoKey;
  export function isDataView(object: unknown): object is DataView;
  export function isDate(object: unknown): object is Date;
  export function isExternal(object: unknown): boolean;
  export function isFloat16Array(object: unknown): boolean;
  export function isFloat32Array(object: unknown): object is Float32Array;
  export function isFloat64Array(object: unknown): object is Float64Array;
  export function isGeneratorFunction(object: unknown): object is GeneratorFunction;
  export function isGeneratorObject(object: unknown): object is Generator;
  export function isInt8Array(object: unknown): object is Int8Array;
  export function isInt16Array(object: unknown): object is Int16Array;
  export function isInt32Array(object: unknown): object is Int32Array;
  export function isKeyObject(object: unknown): object is KeyObject;
  export function isMap(object: unknown): object is Map<unknown, unknown>;
  export function isMapIterator(object: unknown): boolean;
  export function isModuleNamespaceObject(value: unknown): boolean;
  export function isNativeError(object: unknown): object is Error;
  export function isNumberObject(object: unknown): object is Number;
  export function isPromise(object: unknown): object is Promise<unknown>;
  export function isProxy(object: unknown): boolean;
  export function isRegExp(object: unknown): object is RegExp;
  export function isSet(object: unknown): object is Set<unknown>;
  export function isSetIterator(object: unknown): boolean;
  export function isSharedArrayBuffer(object: unknown): object is SharedArrayBuffer;
  export function isStringObject(object: unknown): object is String;
  export function isSymbolObject(object: unknown): object is Symbol;
  export function isTypedArray(object: unknown): object is NodeJS.TypedArray;
  export function isUint8Array(object: unknown): object is Uint8Array;
  export function isUint8ClampedArray(object: unknown): object is Uint8ClampedArray;
  export function isUint16Array(object: unknown): object is Uint16Array;
  export function isUint32Array(object: unknown): object is Uint32Array;
  export function isWeakMap(object: unknown): object is WeakMap<object, unknown>;
  export function isWeakSet(object: unknown): object is WeakSet<object>;

  const types: Omit<typeof import("node:util/types"), "default">;
  export default types;
}

declare module "util/types" {
  export * from "node:util/types";
  export { default } from "node:util/types";
}

// ---------------------------------------------------------------------------
// node:util
// ---------------------------------------------------------------------------

declare module "node:util" {
  export * as types from "node:util/types";

  // promisify / callbackify -------------------------------------------

  export interface CustomPromisifyLegacy<TCustom extends Function> extends Function {
    __promisify__: TCustom;
  }
  export interface CustomPromisifySymbol<TCustom extends Function> extends Function {
    [promisify.custom]: TCustom;
  }
  export type CustomPromisify<TCustom extends Function> = CustomPromisifySymbol<TCustom> | CustomPromisifyLegacy<TCustom>;

  /** Converts a function taking a trailing `(err, value)` callback into one returning a promise. */
  export function promisify<TCustom extends Function>(fn: CustomPromisify<TCustom>): TCustom;
  export function promisify<TArgs extends unknown[], TResult>(
    fn: (...args: [...TArgs, (err: any, result: TResult) => void]) => void,
  ): (...args: TArgs) => Promise<TResult>;
  export function promisify<TArgs extends unknown[]>(
    fn: (...args: [...TArgs, (err?: any) => void]) => void,
  ): (...args: TArgs) => Promise<void>;
  export function promisify(fn: Function): Function;
  export namespace promisify {
    /** `Symbol.for("nodejs.util.promisify.custom")`. */
    export const custom: unique symbol;
  }

  /** Converts a promise-returning function into one taking a trailing `(err, value)` callback. */
  export function callbackify<TArgs extends unknown[], TResult>(
    fn: (...args: TArgs) => Promise<TResult>,
  ): (...args: [...TArgs, (err: NodeJS.ErrnoException | null, result: TResult) => void]) => void;

  // inspect / format --------------------------------------------------

  export interface InspectOptions {
    /** Invoke getters: true for all, "get" for getters without setters, "set" for those with setters. */
    getters?: "get" | "set" | boolean | undefined;
    showHidden?: boolean | undefined;
    /** Defaults to 2; null recurses without limit. */
    depth?: number | null | undefined;
    colors?: boolean | undefined;
    customInspect?: boolean | undefined;
    showProxy?: boolean | undefined;
    maxArrayLength?: number | null | undefined;
    maxStringLength?: number | null | undefined;
    breakLength?: number | undefined;
    compact?: boolean | number | undefined;
    sorted?: boolean | ((a: string, b: string) => number) | undefined;
    numericSeparator?: boolean | undefined;
  }

  export type Style =
    | "special"
    | "number"
    | "bigint"
    | "boolean"
    | "undefined"
    | "null"
    | "string"
    | "symbol"
    | "date"
    | "regexp"
    | "module"
    | "name";

  export interface InspectOptionsStylized extends InspectOptions {
    stylize(text: string, styleType: Style): string;
  }

  export type CustomInspectFunction = (depth: number, options: InspectOptionsStylized, inspect: typeof import("node:util").inspect) => unknown;

  export function inspect(object: unknown, showHidden?: boolean, depth?: number | null, color?: boolean): string;
  export function inspect(object: unknown, options?: InspectOptions): string;
  export namespace inspect {
    /** `Symbol.for("nodejs.util.inspect.custom")`: a method `CustomInspectFunction` that overrides inspection. */
    export const custom: unique symbol;
    export let defaultOptions: InspectOptions;
    export let colors: NodeJS.Dict<[number, number]>;
    export let styles: { [K in Style]: string };
    export let replDefaults: InspectOptions;
  }

  export function format(format?: unknown, ...param: unknown[]): string;
  export function formatWithOptions(inspectOptions: InspectOptions, format?: unknown, ...param: unknown[]): string;
  export function stripVTControlCharacters(str: string): string;

  export type ForegroundColors =
    | "black"
    | "blackBright"
    | "blue"
    | "blueBright"
    | "cyan"
    | "cyanBright"
    | "gray"
    | "green"
    | "greenBright"
    | "grey"
    | "magenta"
    | "magentaBright"
    | "red"
    | "redBright"
    | "white"
    | "whiteBright"
    | "yellow"
    | "yellowBright";
  export type BackgroundColors =
    | "bgBlack"
    | "bgBlackBright"
    | "bgBlue"
    | "bgBlueBright"
    | "bgCyan"
    | "bgCyanBright"
    | "bgGray"
    | "bgGreen"
    | "bgGreenBright"
    | "bgGrey"
    | "bgMagenta"
    | "bgMagentaBright"
    | "bgRed"
    | "bgRedBright"
    | "bgWhite"
    | "bgWhiteBright"
    | "bgYellow"
    | "bgYellowBright";
  export type Modifiers =
    | "blink"
    | "bold"
    | "dim"
    | "doubleunderline"
    | "framed"
    | "hidden"
    | "inverse"
    | "italic"
    | "none"
    | "overlined"
    | "reset"
    | "strikethrough"
    | "underline";
  export type StyleTextFormat = ForegroundColors | BackgroundColors | Modifiers;

  export interface StyleTextOptions {
    /** Only add escape codes when `stream` supports colors. Defaults to true. */
    validateStream?: boolean | undefined;
    stream?: NodeJS.WritableStream | undefined;
  }

  export function styleText(format: StyleTextFormat | readonly StyleTextFormat[], text: string, options?: StyleTextOptions): string;

  // Debugging and deprecation -----------------------------------------

  export type DebugLoggerFunction = (msg: string, ...param: unknown[]) => void;
  export interface DebugLogger extends DebugLoggerFunction {
    /** Whether NODE_DEBUG enables this section. */
    enabled: boolean;
  }

  export function debuglog(section: string, callback?: (fn: DebugLoggerFunction) => void): DebugLogger;
  export const debug: typeof debuglog;
  export function deprecate<T extends Function>(fn: T, msg: string, code?: string): T;

  // Objects and values ------------------------------------------------

  /** Sets `constructor.prototype`'s prototype to `superConstructor.prototype`. Prefer `class extends`. */
  export function inherits(constructor: unknown, superConstructor: unknown): void;
  export function isDeepStrictEqual(val1: unknown, val2: unknown): boolean;
  /** @deprecated Use `String.prototype.toWellFormed`. */
  export function toUSVString(string: string): string;
  /** Resolves when `signal` aborts, unless `resource` is garbage-collected first. */
  export function aborted(signal: NodeJS.AbortSignalLike, resource: object): Promise<void>;
  /** The name of a numeric libuv error code, such as -2 → "ENOENT". */
  export function getSystemErrorName(err: number): string;
  /** Each libuv error code mapped to `[name, description]`. */
  export function getSystemErrorMap(): Map<number, [string, string]>;

  // Encoding ----------------------------------------------------------

  export interface TextDecoderOptions {
    fatal?: boolean | undefined;
    ignoreBOM?: boolean | undefined;
  }

  export interface TextDecodeOptions {
    stream?: boolean | undefined;
  }

  export class TextDecoder {
    constructor(encoding?: string, options?: TextDecoderOptions);
    readonly encoding: string;
    readonly fatal: boolean;
    readonly ignoreBOM: boolean;
    decode(input?: NodeJS.ArrayBufferView | ArrayBuffer | null, options?: TextDecodeOptions): string;
  }

  export interface EncodeIntoResult {
    read: number;
    written: number;
  }

  export class TextEncoder {
    constructor();
    readonly encoding: "utf-8";
    encode(input?: string): Uint8Array<ArrayBuffer>;
    encodeInto(src: string, dest: Uint8Array): EncodeIntoResult;
  }

  // parseArgs ---------------------------------------------------------

  export interface ParseArgsOptionDescriptor {
    type: "string" | "boolean";
    /** A single-character alias. */
    short?: string | undefined;
    multiple?: boolean | undefined;
    default?: string | boolean | readonly string[] | readonly boolean[] | undefined;
  }

  export interface ParseArgsOptionsConfig {
    readonly [longOption: string]: ParseArgsOptionDescriptor;
  }

  export interface ParseArgsConfig {
    /** Defaults to `process.argv` without the executable and script. */
    args?: readonly string[] | undefined;
    options?: ParseArgsOptionsConfig | undefined;
    /** Throw on unknown options and on values of the wrong type. Defaults to true. */
    strict?: boolean | undefined;
    allowPositionals?: boolean | undefined;
    /** Accept `--no-<option>` for boolean options. */
    allowNegative?: boolean | undefined;
    tokens?: boolean | undefined;
  }

  export type ParseArgsOptionValue<O extends ParseArgsOptionDescriptor> = O extends { type: "string" }
    ? O extends { multiple: true } ? string[] : string
    : O extends { multiple: true } ? boolean[] : boolean;

  type ParseArgsStrictValues<O extends ParseArgsOptionsConfig> = {
    -readonly [K in keyof O as O[K] extends { default: {} } ? K : never]: ParseArgsOptionValue<O[K]>;
  } & {
    -readonly [K in keyof O as O[K] extends { default: {} } ? never : K]?: ParseArgsOptionValue<O[K]>;
  };

  /** The `values` of `parseArgs`: typed from `options` unless `strict` is false. */
  export type ParsedValues<T extends ParseArgsConfig> = T extends { strict: false }
    ? NodeJS.Dict<string | boolean | (string | boolean)[]>
    : T extends { options: infer O extends ParseArgsOptionsConfig }
      ? ParseArgsStrictValues<O>
      : {};

  export type ParseArgsToken =
    | {
        kind: "option";
        index: number;
        name: string;
        rawName: string;
        value: string | undefined;
        inlineValue: boolean | undefined;
      }
    | { kind: "positional"; index: number; value: string }
    | { kind: "option-terminator"; index: number };

  export interface ParsedResults<T extends ParseArgsConfig> {
    values: ParsedValues<T>;
    positionals: string[];
    tokens?: ParseArgsToken[] | undefined;
  }

  export function parseArgs<const T extends ParseArgsConfig>(config?: T): ParsedResults<T>;

  const util: Omit<typeof import("node:util"), "default">;
  export default util;
}

declare module "util" {
  export * from "node:util";
  export { default } from "node:util";
}

// ---------------------------------------------------------------------------
// node:async_hooks
// ---------------------------------------------------------------------------

declare module "node:async_hooks" {
  export function executionAsyncId(): number;
  export function executionAsyncResource(): object;
  export function triggerAsyncId(): number;

  export interface HookCallbacks {
    init?(asyncId: number, type: string, triggerAsyncId: number, resource: object): void;
    before?(asyncId: number): void;
    after?(asyncId: number): void;
    promiseResolve?(asyncId: number): void;
    destroy?(asyncId: number): void;
  }

  export interface AsyncHook {
    enable(): this;
    disable(): this;
  }

  export function createHook(callbacks: HookCallbacks): AsyncHook;

  export interface AsyncResourceOptions {
    /** Defaults to `executionAsyncId()`. */
    triggerAsyncId?: number | undefined;
    /** Leave `emitDestroy` to the caller instead of garbage collection. */
    requireManualDestroy?: boolean | undefined;
  }

  export class AsyncResource {
    constructor(type: string, triggerAsyncId?: number | AsyncResourceOptions);
    /** Binds `fn` to a new AsyncResource of `type`, defaulting to `fn.name`. */
    static bind<Func extends (this: ThisArg, ...args: any[]) => any, ThisArg>(fn: Func, type?: string, thisArg?: ThisArg): Func;
    bind<Func extends (...args: any[]) => any>(fn: Func): Func;
    runInAsyncScope<This, TArgs extends unknown[], Result>(
      fn: (this: This, ...args: TArgs) => Result,
      thisArg?: This,
      ...args: TArgs
    ): Result;
    emitDestroy(): this;
    asyncId(): number;
    triggerAsyncId(): number;
  }

  export interface AsyncLocalStorageOptions<T> {
    /** The store outside any `run`. */
    defaultValue?: T | undefined;
    name?: string | undefined;
  }

  export class AsyncLocalStorage<T = unknown> {
    constructor(options?: AsyncLocalStorageOptions<T>);
    readonly name: string;
    /** Binds `fn` to the current execution context. */
    static bind<Func extends (...args: any[]) => any>(fn: Func): Func;
    /** Captures the current context; the result runs a function inside it. */
    static snapshot(): <R, TArgs extends unknown[]>(fn: (...args: TArgs) => R, ...args: TArgs) => R;
    disable(): void;
    getStore(): T | undefined;
    run<R, TArgs extends unknown[]>(store: T, callback: (...args: TArgs) => R, ...args: TArgs): R;
    exit<R, TArgs extends unknown[]>(callback: (...args: TArgs) => R, ...args: TArgs): R;
    enterWith(store: T): void;
  }

  const async_hooks: Omit<typeof import("node:async_hooks"), "default">;
  export default async_hooks;
}

declare module "async_hooks" {
  export * from "node:async_hooks";
  export { default } from "node:async_hooks";
}

// ---------------------------------------------------------------------------
// node:diagnostics_channel
// ---------------------------------------------------------------------------

declare module "node:diagnostics_channel" {
  import { AsyncLocalStorage } from "node:async_hooks";

  export type ChannelListener = (message: unknown, name: string | symbol) => void;

  export function channel(name: string | symbol): Channel;
  export function hasSubscribers(name: string | symbol): boolean;
  export function subscribe(name: string | symbol, onMessage: ChannelListener): void;
  /** Returns whether `onMessage` was subscribed. */
  export function unsubscribe(name: string | symbol, onMessage: ChannelListener): boolean;
  export function tracingChannel<StoreType = unknown, ContextType = object>(
    nameOrChannels: string | TracingChannelCollection<StoreType, ContextType>,
  ): TracingChannel<StoreType, ContextType>;

  /** Created by `channel(name)`; one per name. */
  export class Channel<StoreType = unknown, ContextType = StoreType> {
    private constructor(name: string | symbol);
    readonly name: string | symbol;
    readonly hasSubscribers: boolean;
    publish(message: unknown): void;
    subscribe(onMessage: ChannelListener): void;
    unsubscribe(onMessage: ChannelListener): boolean;
    /** Sets `store` to `transform(context)`, or the context itself, around `runStores`. */
    bindStore(store: AsyncLocalStorage<StoreType>, transform?: (context: ContextType) => StoreType): void;
    unbindStore(store: AsyncLocalStorage<StoreType>): boolean;
    runStores<ThisArg, TArgs extends unknown[], Result>(
      context: ContextType,
      fn: (this: ThisArg, ...args: TArgs) => Result,
      thisArg?: ThisArg,
      ...args: TArgs
    ): Result;
  }

  export interface TracingChannelSubscribers<ContextType> {
    start: (message: ContextType) => void;
    end: (message: ContextType & { error?: unknown; result?: unknown }) => void;
    asyncStart: (message: ContextType & { error?: unknown; result?: unknown }) => void;
    asyncEnd: (message: ContextType & { error?: unknown; result?: unknown }) => void;
    error: (message: ContextType & { error: unknown }) => void;
  }

  export interface TracingChannelCollection<StoreType = unknown, ContextType = StoreType> {
    start: Channel<StoreType, ContextType>;
    end: Channel<StoreType, ContextType>;
    asyncStart: Channel<StoreType, ContextType>;
    asyncEnd: Channel<StoreType, ContextType>;
    error: Channel<StoreType, ContextType>;
  }

  /** Created by `tracingChannel(name)`: the five channels "tracing:<name>:start" and so on. */
  export class TracingChannel<StoreType = unknown, ContextType = object>
    implements TracingChannelCollection<StoreType, ContextType>
  {
    private constructor();
    readonly start: Channel<StoreType, ContextType>;
    readonly end: Channel<StoreType, ContextType>;
    readonly asyncStart: Channel<StoreType, ContextType>;
    readonly asyncEnd: Channel<StoreType, ContextType>;
    readonly error: Channel<StoreType, ContextType>;
    /** Whether any of the five channels has a subscriber. */
    readonly hasSubscribers: boolean;
    subscribe(subscribers: Partial<TracingChannelSubscribers<ContextType>>): void;
    unsubscribe(subscribers: Partial<TracingChannelSubscribers<ContextType>>): boolean;
    traceSync<ThisArg, TArgs extends unknown[], Result>(
      fn: (this: ThisArg, ...args: TArgs) => Result,
      context?: ContextType,
      thisArg?: ThisArg,
      ...args: TArgs
    ): Result;
    tracePromise<ThisArg, TArgs extends unknown[], Result>(
      fn: (this: ThisArg, ...args: TArgs) => Promise<Result>,
      context?: ContextType,
      thisArg?: ThisArg,
      ...args: TArgs
    ): Promise<Result>;
    /** `position` is the callback's argument index; it defaults to the last. */
    traceCallback<ThisArg, TArgs extends unknown[], Result>(
      fn: (this: ThisArg, ...args: TArgs) => Result,
      position?: number,
      context?: ContextType,
      thisArg?: ThisArg,
      ...args: TArgs
    ): Result;
  }

  const diagnostics_channel: Omit<typeof import("node:diagnostics_channel"), "default">;
  export default diagnostics_channel;
}

declare module "diagnostics_channel" {
  export * from "node:diagnostics_channel";
  export { default } from "node:diagnostics_channel";
}
