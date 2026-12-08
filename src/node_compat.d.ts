// Ambient declarations for Offscript's Node.js compatibility layer
// Milestone 1: Buffer, process, setImmediate and the node:buffer, events,
// path, url, querystring, string_decoder, assert, timers and process modules.
// Milestone 2: node:crypto, zlib, util, util/types, async_hooks and
// diagnostics_channel.
// Milestone 3: node:stream, stream/web, stream/promises, stream/consumers,
// http and https.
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
    getuid(): number;
    getgid(): number;
    geteuid(): number;
    getegid(): number;
    getgroups(): number[];
    openStdin(): ReadStream;
    ref(): void;
    unref(): void;
    threadCpuUsage(previousValue?: CpuUsage): CpuUsage;
    loadEnvFile(path?: string): void;
    noDeprecation: boolean;
    debugPort: number;
    sourceMapsEnabled: boolean;
    moduleLoadList: string[];
    domain: unknown;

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
    getBuiltinModule(id: string): Record<string, unknown> | undefined;
    setUncaughtExceptionCaptureCallback(fn: ((err: Error) => void) | null): void;
    hasUncaughtExceptionCaptureCallback(): boolean;
    setSourceMapsEnabled(val: boolean): void;
    getActiveResourcesInfo(): string[];
    constrainedMemory(): number;
    availableMemory(): number;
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

declare class WebSocket {
  static readonly CONNECTING: 0;
  static readonly OPEN: 1;
  static readonly CLOSING: 2;
  static readonly CLOSED: 3;
  readonly CONNECTING: 0;
  readonly OPEN: 1;
  readonly CLOSING: 2;
  readonly CLOSED: 3;
  readonly url: string;
  readonly readyState: number;
  readonly bufferedAmount: number;
  readonly extensions: string;
  readonly protocol: string;
  binaryType: "blob" | "arraybuffer";
  onopen: ((event: unknown) => void) | null;
  onmessage: ((event: { data: unknown }) => void) | null;
  onerror: ((event: unknown) => void) | null;
  onclose: ((event: { code: number; reason: string; wasClean: boolean }) => void) | null;
  constructor(url: string | { readonly href: string }, protocols?: string | string[]);
  send(data: string | ArrayBufferLike | ArrayBufferView): void;
  close(code?: number, reason?: string): void;
  addEventListener(type: string, listener: (event: unknown) => void): void;
  removeEventListener(type: string, listener: (event: unknown) => void): void;
}

declare function setInterval<TArgs extends unknown[]>(
  callback: (...args: TArgs) => void,
  delay?: number,
  ...args: TArgs
): NodeJS.Timeout;
declare function clearInterval(id: NodeJS.Timeout | number | undefined): void;
declare function queueMicrotask(callback: () => void): void;
declare function structuredClone<T>(value: T, options?: { transfer?: unknown[] }): T;
declare function atob(data: string): string;
declare function btoa(data: string): string;

declare class Event {
  constructor(type: string, eventInitDict?: { bubbles?: boolean; cancelable?: boolean; composed?: boolean });
  readonly type: string;
  readonly target: EventTarget | null;
  readonly currentTarget: EventTarget | null;
  readonly bubbles: boolean;
  readonly cancelable: boolean;
  readonly composed: boolean;
  readonly defaultPrevented: boolean;
  readonly timeStamp: number;
  preventDefault(): void;
  stopPropagation(): void;
  stopImmediatePropagation(): void;
}

declare class CustomEvent<T = unknown> extends Event {
  constructor(type: string, eventInitDict?: { bubbles?: boolean; cancelable?: boolean; composed?: boolean; detail?: T });
  readonly detail: T;
}

declare class EventTarget {
  addEventListener(
    type: string,
    listener: ((event: Event) => void) | { handleEvent(event: Event): void } | null,
    options?: boolean | { capture?: boolean; once?: boolean; passive?: boolean; signal?: unknown },
  ): void;
  removeEventListener(
    type: string,
    listener: ((event: Event) => void) | { handleEvent(event: Event): void } | null,
    options?: boolean | { capture?: boolean },
  ): void;
  dispatchEvent(event: Event): boolean;
}

declare class Blob {
  constructor(
    blobParts?: ReadonlyArray<string | ArrayBufferLike | ArrayBufferView | Blob>,
    options?: { type?: string; endings?: "transparent" | "native" },
  );
  readonly size: number;
  readonly type: string;
  arrayBuffer(): Promise<ArrayBuffer>;
  bytes(): Promise<Uint8Array<ArrayBuffer>>;
  text(): Promise<string>;
  slice(start?: number, end?: number, contentType?: string): Blob;
  stream(): unknown;
}

declare class File extends Blob {
  constructor(
    fileBits: ReadonlyArray<string | ArrayBufferLike | ArrayBufferView | Blob>,
    fileName: string,
    options?: { type?: string; endings?: "transparent" | "native"; lastModified?: number },
  );
  readonly name: string;
  readonly lastModified: number;
}

declare class FormData implements Iterable<[string, string | File]> {
  append(name: string, value: string | Blob, fileName?: string): void;
  delete(name: string): void;
  get(name: string): string | File | null;
  getAll(name: string): Array<string | File>;
  has(name: string): boolean;
  set(name: string, value: string | Blob, fileName?: string): void;
  forEach(callback: (value: string | File, key: string, parent: FormData) => void, thisArg?: unknown): void;
  entries(): IterableIterator<[string, string | File]>;
  keys(): IterableIterator<string>;
  values(): IterableIterator<string | File>;
  [Symbol.iterator](): IterableIterator<[string, string | File]>;
}

declare class WritableStream<W = unknown> {
  constructor(
    underlyingSink?: {
      start?: (controller: { error(e?: unknown): void; readonly signal: unknown }) => void | Promise<void>;
      write?: (chunk: W, controller: { error(e?: unknown): void; readonly signal: unknown }) => void | Promise<void>;
      close?: () => void | Promise<void>;
      abort?: (reason?: unknown) => void | Promise<void>;
    },
    strategy?: { highWaterMark?: number; size?: (chunk: W) => number },
  );
  readonly locked: boolean;
  abort(reason?: unknown): Promise<void>;
  close(): Promise<void>;
  getWriter(): {
    readonly closed: Promise<void>;
    readonly desiredSize: number | null;
    readonly ready: Promise<void>;
    abort(reason?: unknown): Promise<void>;
    close(): Promise<void>;
    releaseLock(): void;
    write(chunk?: W): Promise<void>;
  };
}

declare class TransformStream<I = unknown, O = unknown> {
  constructor(
    transformer?: {
      start?: (controller: { enqueue(chunk?: O): void; error(reason?: unknown): void; terminate(): void; readonly desiredSize: number | null }) => void | Promise<void>;
      transform?: (chunk: I, controller: { enqueue(chunk?: O): void; error(reason?: unknown): void; terminate(): void; readonly desiredSize: number | null }) => void | Promise<void>;
      flush?: (controller: { enqueue(chunk?: O): void; error(reason?: unknown): void; terminate(): void; readonly desiredSize: number | null }) => void | Promise<void>;
    },
    writableStrategy?: { highWaterMark?: number; size?: (chunk: I) => number },
    readableStrategy?: { highWaterMark?: number; size?: (chunk: O) => number },
  );
  readonly readable: unknown;
  readonly writable: WritableStream<I>;
}

declare class MessagePort extends EventTarget {
  onmessage: ((event: { data: unknown }) => void) | null;
  onmessageerror: ((event: Event) => void) | null;
  postMessage(message: unknown, transfer?: unknown[]): void;
  start(): void;
  close(): void;
}

declare class MessageChannel {
  readonly port1: MessagePort;
  readonly port2: MessagePort;
}

declare class BroadcastChannel extends EventTarget {
  constructor(name: string);
  readonly name: string;
  onmessage: ((event: { data: unknown }) => void) | null;
  onmessageerror: ((event: Event) => void) | null;
  postMessage(message: unknown): void;
  close(): void;
}

declare const performance: {
  readonly timeOrigin: number;
  now(): number;
  mark(name: string, options?: { detail?: unknown; startTime?: number }): unknown;
  measure(
    name: string,
    startOrOptions?: string | { detail?: unknown; start?: string | number; duration?: number; end?: string | number },
    endMark?: string,
  ): unknown;
  clearMarks(name?: string): void;
  clearMeasures(name?: string): void;
  getEntries(): unknown[];
  getEntriesByName(name: string, type?: string): unknown[];
  getEntriesByType(type: string): unknown[];
  toJSON(): Record<string, unknown>;
};

declare const crypto: {
  getRandomValues<T extends ArrayBufferView>(array: T): T;
  randomUUID(): string;
  readonly subtle: {
    digest(algorithm: unknown, data: ArrayBufferLike | ArrayBufferView): Promise<ArrayBuffer>;
    encrypt(algorithm: unknown, key: unknown, data: ArrayBufferLike | ArrayBufferView): Promise<ArrayBuffer>;
    decrypt(algorithm: unknown, key: unknown, data: ArrayBufferLike | ArrayBufferView): Promise<ArrayBuffer>;
    sign(algorithm: unknown, key: unknown, data: ArrayBufferLike | ArrayBufferView): Promise<ArrayBuffer>;
    verify(algorithm: unknown, key: unknown, signature: ArrayBufferLike | ArrayBufferView, data: ArrayBufferLike | ArrayBufferView): Promise<boolean>;
    generateKey(algorithm: unknown, extractable: boolean, keyUsages: ReadonlyArray<string>): Promise<any>;
    importKey(format: string, keyData: unknown, algorithm: unknown, extractable: boolean, keyUsages: ReadonlyArray<string>): Promise<any>;
    exportKey(format: string, key: unknown): Promise<any>;
    deriveBits(algorithm: unknown, baseKey: unknown, length: number): Promise<ArrayBuffer>;
    deriveKey(algorithm: unknown, baseKey: unknown, derivedKeyType: unknown, extractable: boolean, keyUsages: ReadonlyArray<string>): Promise<any>;
    wrapKey(format: string, key: unknown, wrappingKey: unknown, wrapAlgorithm: unknown): Promise<ArrayBuffer>;
    unwrapKey(format: string, wrappedKey: ArrayBufferLike | ArrayBufferView, unwrappingKey: unknown, unwrapAlgorithm: unknown, unwrappedKeyAlgorithm: unknown, extractable: boolean, keyUsages: ReadonlyArray<string>): Promise<any>;
  };
};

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
  export function fileURLToPathBuffer(url: string | URL, options?: FileUrlToPathOptions): Buffer;
  export function pathToFileURL(path: string, options?: PathToFileUrlOptions): URL;
  export function urlToHttpOptions(url: URL): UrlToHttpOptions;
  export const URLPattern: unknown;

  const url: {
    URL: typeof URL;
    URLPattern: typeof URLPattern;
    URLSearchParams: typeof URLSearchParams;
    parse: typeof parse;
    format: typeof format;
    resolve: typeof resolve;
    domainToASCII: typeof domainToASCII;
    domainToUnicode: typeof domainToUnicode;
    fileURLToPath: typeof fileURLToPath;
    fileURLToPathBuffer: typeof fileURLToPathBuffer;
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
  export const exitCode: NodeJS.Process["exitCode"];
  export const abort: NodeJS.Process["abort"];
  export const kill: NodeJS.Process["kill"];
  export const nextTick: NodeJS.Process["nextTick"];
  export const uptime: NodeJS.Process["uptime"];
  export const cpuUsage: NodeJS.Process["cpuUsage"];
  export const umask: NodeJS.Process["umask"];
  export const emitWarning: NodeJS.Process["emitWarning"];
  export const getBuiltinModule: NodeJS.Process["getBuiltinModule"];
  export const setUncaughtExceptionCaptureCallback: NodeJS.Process["setUncaughtExceptionCaptureCallback"];
  export const hasUncaughtExceptionCaptureCallback: NodeJS.Process["hasUncaughtExceptionCaptureCallback"];
  export const setSourceMapsEnabled: NodeJS.Process["setSourceMapsEnabled"];
  export const getActiveResourcesInfo: NodeJS.Process["getActiveResourcesInfo"];
  export const constrainedMemory: NodeJS.Process["constrainedMemory"];
  export const availableMemory: NodeJS.Process["availableMemory"];
  export const getuid: NodeJS.Process["getuid"];
  export const geteuid: NodeJS.Process["geteuid"];
  export const getgid: NodeJS.Process["getgid"];
  export const getegid: NodeJS.Process["getegid"];
  export const getgroups: NodeJS.Process["getgroups"];
  export const openStdin: NodeJS.Process["openStdin"];
  export const ref: NodeJS.Process["ref"];
  export const unref: NodeJS.Process["unref"];
  export const threadCpuUsage: NodeJS.Process["threadCpuUsage"];
  export const loadEnvFile: NodeJS.Process["loadEnvFile"];
  export const noDeprecation: NodeJS.Process["noDeprecation"];
  export const debugPort: NodeJS.Process["debugPort"];
  export const sourceMapsEnabled: NodeJS.Process["sourceMapsEnabled"];
  export const moduleLoadList: NodeJS.Process["moduleLoadList"];
  export const domain: NodeJS.Process["domain"];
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
  export function randomUUIDv7(): UUID;
  /** A uniformly distributed integer in [min, max); `min` defaults to 0. */
  export function randomInt(max: number): number;
  export function randomInt(min: number, max: number): number;
  export function randomInt(max: number, callback: (err: Error | null, value: number) => void): void;
  export function randomInt(min: number, max: number, callback: (err: Error | null, value: number) => void): void;
  export function getRandomValues<T extends webcrypto.IntegerTypedArray>(typedArray: T): T;
  /** Constant-time comparison of two views of equal byte length. */
  export function timingSafeEqual(a: NodeJS.ArrayBufferView, b: NodeJS.ArrayBufferView): boolean;

  export interface RsaPublicKey {
    key: KeyLike;
    padding?: number | undefined;
    oaepHash?: string | undefined;
    oaepLabel?: NodeJS.ArrayBufferView | undefined;
    passphrase?: string | Buffer | undefined;
    format?: KeyFormat | undefined;
    type?: "pkcs1" | "spki" | "pkcs8" | "sec1" | undefined;
  }

  export interface RsaPrivateKey {
    key: KeyLike;
    padding?: number | undefined;
    oaepHash?: string | undefined;
    oaepLabel?: NodeJS.ArrayBufferView | undefined;
    passphrase?: string | Buffer | undefined;
    format?: KeyFormat | undefined;
    type?: "pkcs1" | "pkcs8" | "sec1" | undefined;
  }

  export function publicEncrypt(key: RsaPublicKey | RsaPrivateKey | KeyLike, buffer: NodeJS.ArrayBufferView): Buffer<ArrayBuffer>;
  export function privateDecrypt(key: RsaPrivateKey | KeyLike, buffer: NodeJS.ArrayBufferView): Buffer<ArrayBuffer>;
  export function privateEncrypt(key: RsaPrivateKey | KeyLike, buffer: NodeJS.ArrayBufferView): Buffer<ArrayBuffer>;
  export function publicDecrypt(key: RsaPublicKey | RsaPrivateKey | KeyLike, buffer: NodeJS.ArrayBufferView): Buffer<ArrayBuffer>;

  export interface CipherInfo {
    name: string;
    blockSize?: number | undefined;
    ivLength?: number | undefined;
    keyLength: number;
    mode: string;
  }

  export function getCipherInfo(
    nameOrNid: string | number,
    options?: { keyLength?: number | undefined; ivLength?: number | undefined },
  ): CipherInfo | undefined;
  export function setFips(bool: boolean): void;

  export type ECDHKeyFormat = "compressed" | "uncompressed" | "hybrid";

  export class ECDH {
    generateKeys(): Buffer<ArrayBuffer>;
    generateKeys(encoding: BinaryToTextEncoding, format?: ECDHKeyFormat): string;
    computeSecret(otherPublicKey: NodeJS.ArrayBufferView): Buffer<ArrayBuffer>;
    computeSecret(otherPublicKey: string, inputEncoding: BinaryToTextEncoding): Buffer<ArrayBuffer>;
    computeSecret(otherPublicKey: NodeJS.ArrayBufferView, outputEncoding: BinaryToTextEncoding): string;
    computeSecret(otherPublicKey: string, inputEncoding: BinaryToTextEncoding, outputEncoding: BinaryToTextEncoding): string;
    getPrivateKey(): Buffer<ArrayBuffer>;
    getPrivateKey(encoding: BinaryToTextEncoding): string;
    getPublicKey(encoding?: null, format?: ECDHKeyFormat): Buffer<ArrayBuffer>;
    getPublicKey(encoding: BinaryToTextEncoding, format?: ECDHKeyFormat): string;
    setPrivateKey(privateKey: NodeJS.ArrayBufferView): this;
    setPrivateKey(privateKey: string, encoding: BinaryToTextEncoding): this;
    setPublicKey(publicKey: NodeJS.ArrayBufferView): this;
    setPublicKey(publicKey: string, encoding: BinaryToTextEncoding): this;
    static convertKey(
      key: BinaryLike,
      curve: string,
      inputEncoding?: BinaryToTextEncoding,
      outputEncoding?: undefined,
      format?: ECDHKeyFormat,
    ): Buffer<ArrayBuffer>;
    static convertKey(
      key: BinaryLike,
      curve: string,
      inputEncoding: BinaryToTextEncoding | undefined,
      outputEncoding: BinaryToTextEncoding,
      format?: ECDHKeyFormat,
    ): string;
  }

  export function createECDH(curveName: string): ECDH;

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

  export function secureHeapUsed(): { total: number; min: number; used: number; utilization: number };
  export function setEngine(engine: string, flags?: number): void;
  export function getMacs(): string[];
  export class X509Certificate { constructor(buffer: BinaryLike); }
  export class DiffieHellman { constructor(); }
  export class DiffieHellmanGroup { constructor(); }
  export interface Certificate {
    exportChallenge(spkac: BinaryLike, encoding?: BufferEncoding): Buffer;
    exportPublicKey(spkac: BinaryLike, encoding?: BufferEncoding): Buffer;
    verifySpkac(spkac: NodeJS.ArrayBufferView): boolean;
  }
  export interface CertificateConstructor {
    new (): Certificate;
    (): Certificate;
    exportChallenge(spkac: BinaryLike, encoding?: BufferEncoding): Buffer;
    exportPublicKey(spkac: BinaryLike, encoding?: BufferEncoding): Buffer;
    verifySpkac(spkac: NodeJS.ArrayBufferView): boolean;
  }
  export const Certificate: CertificateConstructor;
  export function createDiffieHellman(...args: unknown[]): DiffieHellman;
  export function createDiffieHellmanGroup(name: string): DiffieHellmanGroup;
  export function getDiffieHellman(name: string): DiffieHellmanGroup;
  export function checkPrimeSync(candidate: BinaryLike | bigint, options?: Record<string, unknown>): boolean;
  export function checkPrime(candidate: BinaryLike | bigint, optionsOrCb?: Record<string, unknown> | ((err: Error | null, result: boolean) => void), cb?: (err: Error | null, result: boolean) => void): void;
  export function generatePrimeSync(size: number, options?: Record<string, unknown>): ArrayBuffer | bigint;
  export function generatePrime(size: number, optionsOrCb?: Record<string, unknown> | ((err: Error | null, prime: ArrayBuffer | bigint) => void), cb?: (err: Error | null, prime: ArrayBuffer | bigint) => void): void;
  export function createMac(...args: unknown[]): unknown;
  export function encapsulate(...args: unknown[]): unknown;
  export function decapsulate(...args: unknown[]): unknown;
  export function parsePKCS12(...args: unknown[]): unknown;
  export type Argon2Algorithm = "argon2d" | "argon2i" | "argon2id";
  export interface Argon2Parameters {
    message: BinaryLike;
    nonce: BinaryLike;
    parallelism: number;
    tagLength: number;
    memory: number;
    passes: number;
    secret?: BinaryLike | undefined;
    associatedData?: BinaryLike | undefined;
  }
  export function argon2Sync(algorithm: Argon2Algorithm, parameters: Argon2Parameters): Buffer<ArrayBuffer>;
  export function argon2(
    algorithm: Argon2Algorithm,
    parameters: Argon2Parameters,
    callback: (err: Error | null, derivedKey: Buffer<ArrayBuffer>) => void,
  ): void;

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

  export interface ZstdOptions {
    /** Defaults to `constants.ZSTD_e_continue`. */
    flush?: number | undefined;
    /** Defaults to `constants.ZSTD_e_end`. */
    finishFlush?: number | undefined;
    /** Defaults to 16 KiB. */
    chunkSize?: number | undefined;
    /** Zstd parameters keyed by `constants.ZSTD_c_*` / `constants.ZSTD_d_*`. */
    params?: { [key: number]: boolean | number } | undefined;
    dictionary?: NodeJS.ArrayBufferView | ArrayBuffer | undefined;
    info?: boolean | undefined;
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
  export interface ZstdCompress extends NodeJS.ReadWriteStream, Zlib {}
  export interface ZstdDecompress extends NodeJS.ReadWriteStream, Zlib {}
  export interface Gzip extends NodeJS.ReadWriteStream, Zlib, ZlibParams, ZlibReset {}
  export interface Gunzip extends NodeJS.ReadWriteStream, Zlib, ZlibReset {}
  export interface Deflate extends NodeJS.ReadWriteStream, Zlib, ZlibParams, ZlibReset {}
  export interface Inflate extends NodeJS.ReadWriteStream, Zlib, ZlibReset {}
  export interface DeflateRaw extends NodeJS.ReadWriteStream, Zlib, ZlibParams, ZlibReset {}
  export interface InflateRaw extends NodeJS.ReadWriteStream, Zlib, ZlibReset {}
  export interface Unzip extends NodeJS.ReadWriteStream, Zlib, ZlibReset {}

  export function createBrotliCompress(options?: BrotliOptions): BrotliCompress;
  export function createBrotliDecompress(options?: BrotliOptions): BrotliDecompress;
  export function createZstdCompress(options?: ZstdOptions): ZstdCompress;
  export function createZstdDecompress(options?: ZstdOptions): ZstdDecompress;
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
  export function zstdCompress(buf: InputType, options: ZstdOptions, callback: CompressCallback): void;
  export function zstdCompress(buf: InputType, callback: CompressCallback): void;
  export function zstdCompressSync(buf: InputType, options?: ZstdOptions): Buffer<ArrayBuffer>;
  export function zstdDecompress(buf: InputType, options: ZstdOptions, callback: CompressCallback): void;
  export function zstdDecompress(buf: InputType, callback: CompressCallback): void;
  export function zstdDecompressSync(buf: InputType, options?: ZstdOptions): Buffer<ArrayBuffer>;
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
    // Zstd modes, operations, parameters, and errors.
    readonly ZSTD_COMPRESS: number;
    readonly ZSTD_DECOMPRESS: number;
    readonly ZSTD_CLEVEL_DEFAULT: number;
    readonly ZSTD_e_continue: number;
    readonly ZSTD_e_flush: number;
    readonly ZSTD_e_end: number;
    readonly ZSTD_fast: number;
    readonly ZSTD_dfast: number;
    readonly ZSTD_greedy: number;
    readonly ZSTD_lazy: number;
    readonly ZSTD_lazy2: number;
    readonly ZSTD_btlazy2: number;
    readonly ZSTD_btopt: number;
    readonly ZSTD_btultra: number;
    readonly ZSTD_btultra2: number;
    readonly ZSTD_c_compressionLevel: number;
    readonly ZSTD_c_windowLog: number;
    readonly ZSTD_c_hashLog: number;
    readonly ZSTD_c_chainLog: number;
    readonly ZSTD_c_searchLog: number;
    readonly ZSTD_c_minMatch: number;
    readonly ZSTD_c_targetLength: number;
    readonly ZSTD_c_strategy: number;
    readonly ZSTD_c_enableLongDistanceMatching: number;
    readonly ZSTD_c_ldmHashLog: number;
    readonly ZSTD_c_ldmMinMatch: number;
    readonly ZSTD_c_ldmBucketSizeLog: number;
    readonly ZSTD_c_ldmHashRateLog: number;
    readonly ZSTD_c_contentSizeFlag: number;
    readonly ZSTD_c_checksumFlag: number;
    readonly ZSTD_c_dictIDFlag: number;
    readonly ZSTD_c_nbWorkers: number;
    readonly ZSTD_c_jobSize: number;
    readonly ZSTD_c_overlapLog: number;
    readonly ZSTD_d_windowLogMax: number;
    readonly ZSTD_error_no_error: number;
    readonly ZSTD_error_GENERIC: number;
    readonly ZSTD_error_prefix_unknown: number;
    readonly ZSTD_error_version_unsupported: number;
    readonly ZSTD_error_frameParameter_unsupported: number;
    readonly ZSTD_error_frameParameter_windowTooLarge: number;
    readonly ZSTD_error_corruption_detected: number;
    readonly ZSTD_error_checksum_wrong: number;
    readonly ZSTD_error_literals_headerWrong: number;
    readonly ZSTD_error_dictionary_corrupted: number;
    readonly ZSTD_error_dictionary_wrong: number;
    readonly ZSTD_error_dictionaryCreation_failed: number;
    readonly ZSTD_error_parameter_unsupported: number;
    readonly ZSTD_error_parameter_combination_unsupported: number;
    readonly ZSTD_error_parameter_outOfBound: number;
    readonly ZSTD_error_tableLog_tooLarge: number;
    readonly ZSTD_error_maxSymbolValue_tooLarge: number;
    readonly ZSTD_error_maxSymbolValue_tooSmall: number;
    readonly ZSTD_error_stabilityCondition_notRespected: number;
    readonly ZSTD_error_stage_wrong: number;
    readonly ZSTD_error_init_missing: number;
    readonly ZSTD_error_memory_allocation: number;
    readonly ZSTD_error_workSpace_tooSmall: number;
    readonly ZSTD_error_dstSize_tooSmall: number;
    readonly ZSTD_error_srcSize_wrong: number;
    readonly ZSTD_error_dstBuffer_null: number;
    readonly ZSTD_error_noForwardProgress_destFull: number;
    readonly ZSTD_error_noForwardProgress_inputEmpty: number;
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
  export function parseEnv(content: string): NodeJS.Dict<string>;

  export class MIMEParams {
    delete(name: string): void;
    entries(): IterableIterator<[string, string]>;
    get(name: string): string | null;
    has(name: string): boolean;
    keys(): IterableIterator<string>;
    set(name: string, value: string): void;
    values(): IterableIterator<string>;
    [Symbol.iterator](): IterableIterator<[string, string]>;
    toString(): string;
  }

  export class MIMEType {
    constructor(input: string);
    type: string;
    subtype: string;
    readonly essence: string;
    readonly params: MIMEParams;
    toString(): string;
    toJSON(): string;
  }

  export interface CallSiteObject {
    functionName: string;
    scriptName: string;
    scriptId: string;
    lineNumber: number;
    columnNumber: number;
  }
  export function getCallSites(frameCount?: number | { sourceMap?: boolean | undefined }, options?: { sourceMap?: boolean | undefined }): CallSiteObject[];
  export function convertProcessSignalToExitCode(signal: string | number): number;
  export function transferableAbortController(): unknown;
  export function transferableAbortSignal<T>(signal: T): T;
  export function setTraceSigInt(enable: boolean): void;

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

// ===========================================================================
// Milestone 3
// ===========================================================================

// ---------------------------------------------------------------------------
// node:stream/web
// ---------------------------------------------------------------------------
//
// The WHATWG Streams classes. They are module-scoped, so they neither clash
// with nor depend on the smaller global ReadableStream of http/host.d.ts.

declare module "node:stream/web" {
  export type BufferSource = ArrayBufferView | ArrayBuffer;
  export type ReadableStreamType = "bytes";
  export type ReadableStreamReaderMode = "byob";
  export type CompressionFormat = "deflate" | "deflate-raw" | "gzip";

  // Queuing strategies.

  export interface QueuingStrategySize<T = any> {
    (chunk: T): number;
  }

  export interface QueuingStrategy<T = any> {
    highWaterMark?: number | undefined;
    size?: QueuingStrategySize<T> | undefined;
  }

  export interface QueuingStrategyInit {
    /** Counted in bytes (ByteLengthQueuingStrategy) or chunks (CountQueuingStrategy). */
    highWaterMark: number;
  }

  export class ByteLengthQueuingStrategy implements QueuingStrategy<ArrayBufferView> {
    constructor(init: QueuingStrategyInit);
    readonly highWaterMark: number;
    readonly size: QueuingStrategySize<ArrayBufferView>;
  }

  export class CountQueuingStrategy implements QueuingStrategy {
    constructor(init: QueuingStrategyInit);
    readonly highWaterMark: number;
    readonly size: QueuingStrategySize;
  }

  // Readable side.

  export interface ReadableStreamReadValueResult<T> {
    done: false;
    value: T;
  }

  export interface ReadableStreamReadDoneResult<T> {
    done: true;
    value: T | undefined;
  }

  export type ReadableStreamReadResult<T> = ReadableStreamReadValueResult<T> | ReadableStreamReadDoneResult<T>;

  export type ReadableStreamController<T> = ReadableStreamDefaultController<T> | ReadableByteStreamController;

  export interface UnderlyingSourceStartCallback<R> {
    (controller: ReadableStreamController<R>): any;
  }

  export interface UnderlyingSourcePullCallback<R> {
    (controller: ReadableStreamController<R>): void | PromiseLike<void>;
  }

  export interface UnderlyingSourceCancelCallback {
    (reason?: any): void | PromiseLike<void>;
  }

  export interface UnderlyingDefaultSource<R = any> {
    start?: ((controller: ReadableStreamDefaultController<R>) => any) | undefined;
    pull?: ((controller: ReadableStreamDefaultController<R>) => void | PromiseLike<void>) | undefined;
    cancel?: UnderlyingSourceCancelCallback | undefined;
    type?: undefined;
  }

  export interface UnderlyingByteSource {
    start?: ((controller: ReadableByteStreamController) => any) | undefined;
    pull?: ((controller: ReadableByteStreamController) => void | PromiseLike<void>) | undefined;
    cancel?: UnderlyingSourceCancelCallback | undefined;
    type: "bytes";
    autoAllocateChunkSize?: number | undefined;
  }

  export interface UnderlyingSource<R = any> {
    start?: UnderlyingSourceStartCallback<R> | undefined;
    pull?: UnderlyingSourcePullCallback<R> | undefined;
    cancel?: UnderlyingSourceCancelCallback | undefined;
    type?: ReadableStreamType | undefined;
    autoAllocateChunkSize?: number | undefined;
  }

  export interface StreamPipeOptions extends NodeJS.Abortable {
    preventAbort?: boolean | undefined;
    preventCancel?: boolean | undefined;
    preventClose?: boolean | undefined;
  }

  export interface ReadableWritablePair<R = any, W = any> {
    readable: ReadableStream<R>;
    /** Data written here is what appears, transformed, on `readable`. */
    writable: WritableStream<W>;
  }

  export interface ReadableStreamGetReaderOptions {
    mode?: ReadableStreamReaderMode | undefined;
  }

  export interface ReadableStreamIteratorOptions {
    /** Keep the stream open when the iteration ends early. */
    preventCancel?: boolean | undefined;
  }

  export interface ReadableStreamAsyncIterator<T> extends AsyncIterableIterator<T> {
    [Symbol.asyncIterator](): ReadableStreamAsyncIterator<T>;
  }

  export interface ReadableStream<R = any> {
    readonly locked: boolean;
    cancel(reason?: unknown): Promise<void>;
    getReader(options: { mode: "byob" }): ReadableStreamBYOBReader;
    getReader(): ReadableStreamDefaultReader<R>;
    getReader(options?: ReadableStreamGetReaderOptions): ReadableStreamReader<R>;
    pipeThrough<T>(transform: ReadableWritablePair<T, R>, options?: StreamPipeOptions): ReadableStream<T>;
    pipeTo(destination: WritableStream<R>, options?: StreamPipeOptions): Promise<void>;
    tee(): [ReadableStream<R>, ReadableStream<R>];
    values(options?: ReadableStreamIteratorOptions): ReadableStreamAsyncIterator<R>;
    [Symbol.asyncIterator](options?: ReadableStreamIteratorOptions): ReadableStreamAsyncIterator<R>;
  }

  export const ReadableStream: {
    readonly prototype: ReadableStream;
    new (
      underlyingSource: UnderlyingByteSource,
      strategy?: { highWaterMark?: number | undefined },
    ): ReadableStream<Uint8Array<ArrayBuffer>>;
    new <R = any>(underlyingSource: UnderlyingDefaultSource<R>, strategy?: QueuingStrategy<R>): ReadableStream<R>;
    new <R = any>(underlyingSource?: UnderlyingSource<R>, strategy?: QueuingStrategy<R>): ReadableStream<R>;
    from<T>(iterable: Iterable<T | PromiseLike<T>> | AsyncIterable<T>): ReadableStream<T>;
  };

  export type ReadableStreamReader<T> = ReadableStreamDefaultReader<T> | ReadableStreamBYOBReader;

  export class ReadableStreamDefaultReader<R = any> {
    constructor(stream: ReadableStream<R>);
    readonly closed: Promise<void>;
    cancel(reason?: unknown): Promise<void>;
    read(): Promise<ReadableStreamReadResult<R>>;
    releaseLock(): void;
  }

  export interface ReadableStreamBYOBReaderReadOptions {
    /** Resolve only once at least this many elements are filled. */
    min?: number | undefined;
  }

  export class ReadableStreamBYOBReader {
    constructor(stream: ReadableStream<Uint8Array>);
    readonly closed: Promise<void>;
    cancel(reason?: unknown): Promise<void>;
    read<T extends ArrayBufferView>(view: T, options?: ReadableStreamBYOBReaderReadOptions): Promise<ReadableStreamReadResult<T>>;
    releaseLock(): void;
  }

  export class ReadableStreamDefaultController<R = any> {
    private constructor();
    readonly desiredSize: number | null;
    close(): void;
    enqueue(chunk?: R): void;
    error(e?: unknown): void;
  }

  export class ReadableByteStreamController {
    private constructor();
    readonly byobRequest: ReadableStreamBYOBRequest | null;
    readonly desiredSize: number | null;
    close(): void;
    enqueue(chunk: ArrayBufferView): void;
    error(e?: unknown): void;
  }

  export class ReadableStreamBYOBRequest {
    private constructor();
    readonly view: ArrayBufferView | null;
    respond(bytesWritten: number): void;
    respondWithNewView(view: ArrayBufferView): void;
  }

  // Writable side.

  export interface UnderlyingSinkStartCallback {
    (controller: WritableStreamDefaultController): any;
  }

  export interface UnderlyingSinkWriteCallback<W> {
    (chunk: W, controller: WritableStreamDefaultController): void | PromiseLike<void>;
  }

  export interface UnderlyingSinkCloseCallback {
    (): void | PromiseLike<void>;
  }

  export interface UnderlyingSinkAbortCallback {
    (reason?: any): void | PromiseLike<void>;
  }

  export interface UnderlyingSink<W = any> {
    start?: UnderlyingSinkStartCallback | undefined;
    write?: UnderlyingSinkWriteCallback<W> | undefined;
    close?: UnderlyingSinkCloseCallback | undefined;
    abort?: UnderlyingSinkAbortCallback | undefined;
    type?: undefined;
  }

  export class WritableStream<W = any> {
    constructor(underlyingSink?: UnderlyingSink<W>, strategy?: QueuingStrategy<W>);
    readonly locked: boolean;
    abort(reason?: unknown): Promise<void>;
    close(): Promise<void>;
    getWriter(): WritableStreamDefaultWriter<W>;
  }

  export class WritableStreamDefaultWriter<W = any> {
    constructor(stream: WritableStream<W>);
    readonly closed: Promise<void>;
    readonly desiredSize: number | null;
    readonly ready: Promise<void>;
    abort(reason?: unknown): Promise<void>;
    close(): Promise<void>;
    releaseLock(): void;
    write(chunk?: W): Promise<void>;
  }

  export class WritableStreamDefaultController {
    private constructor();
    /** Aborts when the stream is aborted, so a pending sink write can stop. */
    readonly signal: NodeJS.AbortSignalLike;
    error(e?: unknown): void;
  }

  // Transforms.

  export interface TransformerStartCallback<O> {
    (controller: TransformStreamDefaultController<O>): any;
  }

  export interface TransformerTransformCallback<I, O> {
    (chunk: I, controller: TransformStreamDefaultController<O>): void | PromiseLike<void>;
  }

  export interface TransformerFlushCallback<O> {
    (controller: TransformStreamDefaultController<O>): void | PromiseLike<void>;
  }

  export interface TransformerCancelCallback {
    (reason: any): void | PromiseLike<void>;
  }

  export interface Transformer<I = any, O = any> {
    start?: TransformerStartCallback<O> | undefined;
    transform?: TransformerTransformCallback<I, O> | undefined;
    flush?: TransformerFlushCallback<O> | undefined;
    cancel?: TransformerCancelCallback | undefined;
    readableType?: undefined;
    writableType?: undefined;
  }

  export class TransformStream<I = any, O = any> {
    constructor(
      transformer?: Transformer<I, O>,
      writableStrategy?: QueuingStrategy<I>,
      readableStrategy?: QueuingStrategy<O>,
    );
    readonly readable: ReadableStream<O>;
    readonly writable: WritableStream<I>;
  }

  export class TransformStreamDefaultController<O = any> {
    private constructor();
    readonly desiredSize: number | null;
    enqueue(chunk?: O): void;
    error(reason?: unknown): void;
    terminate(): void;
  }

  // Encoding and compression transforms.

  export class TextEncoderStream {
    constructor();
    readonly encoding: "utf-8";
    readonly readable: ReadableStream<Uint8Array<ArrayBuffer>>;
    readonly writable: WritableStream<string>;
  }

  export interface TextDecoderStreamOptions {
    fatal?: boolean | undefined;
    ignoreBOM?: boolean | undefined;
  }

  export class TextDecoderStream {
    constructor(encoding?: string, options?: TextDecoderStreamOptions);
    readonly encoding: string;
    readonly fatal: boolean;
    readonly ignoreBOM: boolean;
    readonly readable: ReadableStream<string>;
    readonly writable: WritableStream<BufferSource>;
  }

  export class CompressionStream {
    constructor(format: CompressionFormat);
    readonly readable: ReadableStream<Uint8Array<ArrayBuffer>>;
    readonly writable: WritableStream<BufferSource>;
  }

  export class DecompressionStream {
    constructor(format: CompressionFormat);
    readonly readable: ReadableStream<Uint8Array<ArrayBuffer>>;
    readonly writable: WritableStream<BufferSource>;
  }

  const web: Omit<typeof import("node:stream/web"), "default">;
  export default web;
}

declare module "stream/web" {
  export * from "node:stream/web";
  export { default } from "node:stream/web";
}

// ---------------------------------------------------------------------------
// node:stream
// ---------------------------------------------------------------------------

declare module "node:stream" {
  import { EventEmitter } from "node:events";
  import {
    ReadableStream as WebReadableStream,
    WritableStream as WebWritableStream,
    QueuingStrategy as WebQueuingStrategy,
  } from "node:stream/web";
  import type { Blob } from "node:stream/consumers";

  /**
   * Any WHATWG-style readable stream, including the global ReadableStream
   * (`response.body`) as well as node:stream/web's.
   */
  export interface WebReadableStreamLike {
    readonly locked: boolean;
    getReader(): {
      read(): Promise<{ done: boolean; value?: unknown }>;
      releaseLock(): void;
      cancel(reason?: unknown): Promise<void>;
    };
    cancel(reason?: unknown): Promise<void>;
  }

  /** Every stream shape the module-level helpers accept. */
  export type AnyStream =
    | NodeJS.ReadableStream
    | NodeJS.WritableStream
    | NodeJS.ReadWriteStream
    | WebReadableStream<any>
    | WebWritableStream<any>;

  // Options.

  export interface StreamOptions<T extends Stream> extends NodeJS.Abortable {
    /** Emit "close" after destruction. Defaults to true. */
    emitClose?: boolean | undefined;
    highWaterMark?: number | undefined;
    objectMode?: boolean | undefined;
    construct?(this: T, callback: (error?: Error | null) => void): void;
    destroy?(this: T, error: Error | null, callback: (error?: Error | null) => void): void;
    autoDestroy?: boolean | undefined;
  }

  export interface ReadableOptions<T extends Readable = Readable> extends StreamOptions<T> {
    encoding?: BufferEncoding | undefined;
    read?(this: T, size: number): void;
  }

  export interface WritableOptions<T extends Writable = Writable> extends StreamOptions<T> {
    decodeStrings?: boolean | undefined;
    defaultEncoding?: BufferEncoding | undefined;
    write?(this: T, chunk: any, encoding: BufferEncoding, callback: (error?: Error | null) => void): void;
    writev?(
      this: T,
      chunks: Array<{ chunk: any; encoding: BufferEncoding }>,
      callback: (error?: Error | null) => void,
    ): void;
    final?(this: T, callback: (error?: Error | null) => void): void;
  }

  export interface DuplexOptions<T extends Duplex = Duplex> extends ReadableOptions<T>, WritableOptions<T> {
    /** Keep the writable side open after the readable side ends. Defaults to true. */
    allowHalfOpen?: boolean | undefined;
    readableObjectMode?: boolean | undefined;
    writableObjectMode?: boolean | undefined;
    readableHighWaterMark?: number | undefined;
    writableHighWaterMark?: number | undefined;
    writableCorked?: number | undefined;
  }

  export type TransformCallback = (error?: Error | null, data?: any) => void;

  export interface TransformOptions<T extends Transform = Transform> extends DuplexOptions<T> {
    transform?(this: T, chunk: any, encoding: BufferEncoding, callback: TransformCallback): void;
    flush?(this: T, callback: TransformCallback): void;
  }

  export interface ArrayOptions extends NodeJS.Abortable {
    /** Calls of the callback allowed to run at once. Defaults to 1. */
    concurrency?: number | undefined;
  }

  export interface ReadableIteratorOptions {
    /** Destroy the stream when the loop exits early. Defaults to true. */
    destroyOnReturn?: boolean | undefined;
  }

  export interface FinishedOptions extends NodeJS.Abortable {
    error?: boolean | undefined;
    readable?: boolean | undefined;
    writable?: boolean | undefined;
    /** Remove the listeners `finished` added once the callback runs. */
    cleanup?: boolean | undefined;
  }

  export interface PipelineOptions extends NodeJS.Abortable {
    /** End the destination when the source ends. Defaults to true. */
    end?: boolean | undefined;
  }

  /** A pipe handle (`process.stdin._handle` and the like). */
  export interface Pipe {
    close(): void;
    hasRef(): boolean;
    ref(): void;
    unref(): void;
  }

  // Event maps.

  export interface ReadableEventMap {
    close: [];
    data: [chunk: any];
    end: [];
    error: [err: Error];
    pause: [];
    readable: [];
    resume: [];
  }

  export interface WritableEventMap {
    close: [];
    drain: [];
    error: [err: Error];
    finish: [];
    pipe: [src: Readable];
    unpipe: [src: Readable];
  }

  export interface DuplexEventMap extends ReadableEventMap, WritableEventMap {}

  // Classes.

  /** The legacy base class of every Node.js stream. */
  export class Stream extends EventEmitter {
    constructor(options?: StreamOptions<Stream>);
    pipe<T extends NodeJS.WritableStream>(destination: T, options?: { end?: boolean | undefined }): T;
  }

  export class Readable extends Stream implements NodeJS.ReadableStream {
    constructor(options?: ReadableOptions);

    static from(iterable: Iterable<any> | AsyncIterable<any>, options?: ReadableOptions): Readable;
    static fromWeb(
      readableStream: WebReadableStream<any> | WebReadableStreamLike,
      options?: Pick<ReadableOptions, "encoding" | "highWaterMark" | "objectMode" | "signal">,
    ): Readable;
    static toWeb(
      streamReadable: Readable,
      options?: { strategy?: WebQueuingStrategy | undefined },
    ): WebReadableStream;
    /** Whether the stream has been read from or cancelled. */
    static isDisturbed(stream: Readable | NodeJS.ReadableStream | WebReadableStream<any>): boolean;

    readable: boolean;
    readonly readableAborted: boolean;
    readonly readableDidRead: boolean;
    readonly readableEncoding: BufferEncoding | null;
    readonly readableEnded: boolean;
    readonly readableFlowing: boolean | null;
    readonly readableHighWaterMark: number;
    readonly readableLength: number;
    readonly readableObjectMode: boolean;
    destroyed: boolean;
    readonly closed: boolean;
    readonly errored: Error | null;

    _construct?(callback: (error?: Error | null) => void): void;
    _read(size: number): void;
    _destroy(error: Error | null, callback: (error?: Error | null) => void): void;

    read(size?: number): any;
    setEncoding(encoding: BufferEncoding): this;
    pause(): this;
    resume(): this;
    isPaused(): boolean;
    unpipe(destination?: NodeJS.WritableStream): this;
    unshift(chunk: any, encoding?: BufferEncoding): void;
    wrap(stream: NodeJS.ReadableStream): this;
    push(chunk: any, encoding?: BufferEncoding): boolean;
    destroy(error?: Error): this;

    iterator(options?: ReadableIteratorOptions): AsyncIterableIterator<any>;
    map(fn: (data: any, options?: NodeJS.Abortable) => any, options?: ArrayOptions): Readable;
    filter(fn: (data: any, options?: NodeJS.Abortable) => boolean | Promise<boolean>, options?: ArrayOptions): Readable;
    forEach(fn: (data: any, options?: NodeJS.Abortable) => void | Promise<void>, options?: ArrayOptions): Promise<void>;
    toArray(options?: ArrayOptions): Promise<any[]>;
    some(fn: (data: any, options?: NodeJS.Abortable) => boolean | Promise<boolean>, options?: ArrayOptions): Promise<boolean>;
    find<T>(fn: (data: any, options?: NodeJS.Abortable) => data is T, options?: ArrayOptions): Promise<T | undefined>;
    find(fn: (data: any, options?: NodeJS.Abortable) => boolean | Promise<boolean>, options?: ArrayOptions): Promise<any>;
    every(fn: (data: any, options?: NodeJS.Abortable) => boolean | Promise<boolean>, options?: ArrayOptions): Promise<boolean>;
    flatMap(fn: (data: any, options?: NodeJS.Abortable) => any, options?: ArrayOptions): Readable;
    drop(limit: number, options?: NodeJS.Abortable): Readable;
    take(limit: number, options?: NodeJS.Abortable): Readable;
    reduce<T = any>(fn: (previous: any, data: any, options?: NodeJS.Abortable) => T, initial?: undefined, options?: NodeJS.Abortable): Promise<T>;
    reduce<T = any>(fn: (previous: T, data: any, options?: NodeJS.Abortable) => T, initial: T, options?: NodeJS.Abortable): Promise<T>;

    addListener<K extends keyof ReadableEventMap>(event: K, listener: (...args: ReadableEventMap[K]) => void): this;
    addListener(event: string | symbol, listener: (...args: any[]) => void): this;
    on<K extends keyof ReadableEventMap>(event: K, listener: (...args: ReadableEventMap[K]) => void): this;
    on(event: string | symbol, listener: (...args: any[]) => void): this;
    once<K extends keyof ReadableEventMap>(event: K, listener: (...args: ReadableEventMap[K]) => void): this;
    once(event: string | symbol, listener: (...args: any[]) => void): this;

    [Symbol.asyncIterator](): AsyncIterableIterator<any>;
  }

  export class Writable extends Stream implements NodeJS.WritableStream {
    constructor(options?: WritableOptions);

    static fromWeb(
      writableStream: WebWritableStream<any>,
      options?: Pick<WritableOptions, "decodeStrings" | "highWaterMark" | "objectMode" | "signal">,
    ): Writable;
    static toWeb(streamWritable: Writable): WebWritableStream;

    writable: boolean;
    readonly writableAborted: boolean;
    readonly writableEnded: boolean;
    readonly writableFinished: boolean;
    readonly writableHighWaterMark: number;
    readonly writableLength: number;
    readonly writableObjectMode: boolean;
    readonly writableCorked: number;
    readonly writableNeedDrain: boolean;
    destroyed: boolean;
    readonly closed: boolean;
    readonly errored: Error | null;

    _write(chunk: any, encoding: BufferEncoding, callback: (error?: Error | null) => void): void;
    _writev?(chunks: Array<{ chunk: any; encoding: BufferEncoding }>, callback: (error?: Error | null) => void): void;
    _construct?(callback: (error?: Error | null) => void): void;
    _destroy(error: Error | null, callback: (error?: Error | null) => void): void;
    _final(callback: (error?: Error | null) => void): void;

    write(chunk: any, callback?: (error: Error | null | undefined) => void): boolean;
    write(chunk: any, encoding: BufferEncoding, callback?: (error: Error | null | undefined) => void): boolean;
    setDefaultEncoding(encoding: BufferEncoding): this;
    end(cb?: () => void): this;
    end(chunk: any, cb?: () => void): this;
    end(chunk: any, encoding: BufferEncoding, cb?: () => void): this;
    cork(): void;
    uncork(): void;
    destroy(error?: Error): this;

    addListener<K extends keyof WritableEventMap>(event: K, listener: (...args: WritableEventMap[K]) => void): this;
    addListener(event: string | symbol, listener: (...args: any[]) => void): this;
    on<K extends keyof WritableEventMap>(event: K, listener: (...args: WritableEventMap[K]) => void): this;
    on(event: string | symbol, listener: (...args: any[]) => void): this;
    once<K extends keyof WritableEventMap>(event: K, listener: (...args: WritableEventMap[K]) => void): this;
    once(event: string | symbol, listener: (...args: any[]) => void): this;
  }

  /**
   * Both a Readable and a Writable. At runtime it inherits Readable's
   * prototype; here it restates both sides so that it is assignable to each.
   */
  export class Duplex extends Stream implements NodeJS.ReadWriteStream, Readable, Writable {
    constructor(options?: DuplexOptions);

    static from(
      src:
        | Stream
        | NodeJS.ReadableStream
        | NodeJS.WritableStream
        | Blob
        | string
        | Iterable<any>
        | AsyncIterable<any>
        | ((source: AsyncIterable<any>) => AsyncIterable<any> | Promise<any>)
        | Promise<any>
        | WebReadableStream<any>
        | WebWritableStream<any>
        | { readable?: Readable | WebReadableStream<any> | undefined; writable?: Writable | WebWritableStream<any> | undefined },
    ): Duplex;
    static fromWeb(
      pair: { readable: WebReadableStream<any>; writable: WebWritableStream<any> },
      options?: Pick<DuplexOptions, "allowHalfOpen" | "decodeStrings" | "encoding" | "highWaterMark" | "objectMode" | "signal">,
    ): Duplex;
    static toWeb(streamDuplex: Duplex): { readable: WebReadableStream; writable: WebWritableStream };

    readonly allowHalfOpen: boolean;

    // Readable side.
    readable: boolean;
    readonly readableAborted: boolean;
    readonly readableDidRead: boolean;
    readonly readableEncoding: BufferEncoding | null;
    readonly readableEnded: boolean;
    readonly readableFlowing: boolean | null;
    readonly readableHighWaterMark: number;
    readonly readableLength: number;
    readonly readableObjectMode: boolean;
    _read(size: number): void;
    read(size?: number): any;
    setEncoding(encoding: BufferEncoding): this;
    pause(): this;
    resume(): this;
    isPaused(): boolean;
    unpipe(destination?: NodeJS.WritableStream): this;
    unshift(chunk: any, encoding?: BufferEncoding): void;
    wrap(stream: NodeJS.ReadableStream): this;
    push(chunk: any, encoding?: BufferEncoding): boolean;
    iterator(options?: ReadableIteratorOptions): AsyncIterableIterator<any>;
    map(fn: (data: any, options?: NodeJS.Abortable) => any, options?: ArrayOptions): Readable;
    filter(fn: (data: any, options?: NodeJS.Abortable) => boolean | Promise<boolean>, options?: ArrayOptions): Readable;
    forEach(fn: (data: any, options?: NodeJS.Abortable) => void | Promise<void>, options?: ArrayOptions): Promise<void>;
    toArray(options?: ArrayOptions): Promise<any[]>;
    some(fn: (data: any, options?: NodeJS.Abortable) => boolean | Promise<boolean>, options?: ArrayOptions): Promise<boolean>;
    find<T>(fn: (data: any, options?: NodeJS.Abortable) => data is T, options?: ArrayOptions): Promise<T | undefined>;
    find(fn: (data: any, options?: NodeJS.Abortable) => boolean | Promise<boolean>, options?: ArrayOptions): Promise<any>;
    every(fn: (data: any, options?: NodeJS.Abortable) => boolean | Promise<boolean>, options?: ArrayOptions): Promise<boolean>;
    flatMap(fn: (data: any, options?: NodeJS.Abortable) => any, options?: ArrayOptions): Readable;
    drop(limit: number, options?: NodeJS.Abortable): Readable;
    take(limit: number, options?: NodeJS.Abortable): Readable;
    reduce<T = any>(fn: (previous: any, data: any, options?: NodeJS.Abortable) => T, initial?: undefined, options?: NodeJS.Abortable): Promise<T>;
    reduce<T = any>(fn: (previous: T, data: any, options?: NodeJS.Abortable) => T, initial: T, options?: NodeJS.Abortable): Promise<T>;
    [Symbol.asyncIterator](): AsyncIterableIterator<any>;

    // Writable side.
    writable: boolean;
    readonly writableAborted: boolean;
    readonly writableEnded: boolean;
    readonly writableFinished: boolean;
    readonly writableHighWaterMark: number;
    readonly writableLength: number;
    readonly writableObjectMode: boolean;
    readonly writableCorked: number;
    readonly writableNeedDrain: boolean;
    _write(chunk: any, encoding: BufferEncoding, callback: (error?: Error | null) => void): void;
    _writev?(chunks: Array<{ chunk: any; encoding: BufferEncoding }>, callback: (error?: Error | null) => void): void;
    _final(callback: (error?: Error | null) => void): void;
    write(chunk: any, callback?: (error: Error | null | undefined) => void): boolean;
    write(chunk: any, encoding: BufferEncoding, callback?: (error: Error | null | undefined) => void): boolean;
    setDefaultEncoding(encoding: BufferEncoding): this;
    end(cb?: () => void): this;
    end(chunk: any, cb?: () => void): this;
    end(chunk: any, encoding: BufferEncoding, cb?: () => void): this;
    cork(): void;
    uncork(): void;

    // Both.
    destroyed: boolean;
    readonly closed: boolean;
    readonly errored: Error | null;
    _construct?(callback: (error?: Error | null) => void): void;
    _destroy(error: Error | null, callback: (error?: Error | null) => void): void;
    destroy(error?: Error): this;

    addListener<K extends keyof DuplexEventMap>(event: K, listener: (...args: DuplexEventMap[K]) => void): this;
    addListener(event: string | symbol, listener: (...args: any[]) => void): this;
    on<K extends keyof DuplexEventMap>(event: K, listener: (...args: DuplexEventMap[K]) => void): this;
    on(event: string | symbol, listener: (...args: any[]) => void): this;
    once<K extends keyof DuplexEventMap>(event: K, listener: (...args: DuplexEventMap[K]) => void): this;
    once(event: string | symbol, listener: (...args: any[]) => void): this;
  }

  export class Transform extends Duplex {
    constructor(options?: TransformOptions);
    _transform(chunk: any, encoding: BufferEncoding, callback: TransformCallback): void;
    _flush(callback: TransformCallback): void;
  }

  export class PassThrough extends Transform {}

  // pipeline() and finished().

  export type PipelineSourceFunction<T> = (options: { signal: NodeJS.AbortSignalLike }) => Iterable<T> | AsyncIterable<T>;
  export type PipelineSource<T> = Iterable<T> | AsyncIterable<T> | NodeJS.ReadableStream | PipelineSourceFunction<T>;
  export type PipelineTransform<S extends PipelineTransformSource<any>, U> =
    | NodeJS.ReadWriteStream
    | ((
        source: S extends (...args: any[]) => Iterable<infer ST> | AsyncIterable<infer ST> ? AsyncIterable<ST> : S,
        options: { signal: NodeJS.AbortSignalLike },
      ) => AsyncIterable<U>);
  export type PipelineTransformSource<T> = PipelineSource<T> | PipelineTransform<any, T>;
  export type PipelineDestinationIterableFunction<T> = (
    source: AsyncIterable<T>,
    options: { signal: NodeJS.AbortSignalLike },
  ) => AsyncIterable<any>;
  export type PipelineDestinationPromiseFunction<T, P> = (
    source: AsyncIterable<T>,
    options: { signal: NodeJS.AbortSignalLike },
  ) => Promise<P>;
  export type PipelineDestination<S extends PipelineTransformSource<any>, P> =
    S extends PipelineTransformSource<infer ST>
      ? NodeJS.WritableStream | PipelineDestinationIterableFunction<ST> | PipelineDestinationPromiseFunction<ST, P>
      : never;
  export type PipelineCallback<S extends PipelineDestination<any, any>> =
    S extends PipelineDestinationPromiseFunction<any, infer P>
      ? (err: NodeJS.ErrnoException | null, value: P) => void
      : (err: NodeJS.ErrnoException | null) => void;
  export type PipelinePromise<S extends PipelineDestination<any, any>> =
    S extends PipelineDestinationPromiseFunction<any, infer P> ? Promise<P> : Promise<void>;
  type PipelineResult<B> = B extends NodeJS.WritableStream ? B : NodeJS.WritableStream;

  export function pipeline<A extends PipelineSource<any>, B extends PipelineDestination<A, any>>(
    source: A,
    destination: B,
    callback: PipelineCallback<B>,
  ): PipelineResult<B>;
  export function pipeline<
    A extends PipelineSource<any>,
    T1 extends PipelineTransform<A, any>,
    B extends PipelineDestination<T1, any>,
  >(source: A, transform1: T1, destination: B, callback: PipelineCallback<B>): PipelineResult<B>;
  export function pipeline<
    A extends PipelineSource<any>,
    T1 extends PipelineTransform<A, any>,
    T2 extends PipelineTransform<T1, any>,
    B extends PipelineDestination<T2, any>,
  >(source: A, transform1: T1, transform2: T2, destination: B, callback: PipelineCallback<B>): PipelineResult<B>;
  export function pipeline<
    A extends PipelineSource<any>,
    T1 extends PipelineTransform<A, any>,
    T2 extends PipelineTransform<T1, any>,
    T3 extends PipelineTransform<T2, any>,
    B extends PipelineDestination<T3, any>,
  >(
    source: A,
    transform1: T1,
    transform2: T2,
    transform3: T3,
    destination: B,
    callback: PipelineCallback<B>,
  ): PipelineResult<B>;
  export function pipeline(
    streams: ReadonlyArray<NodeJS.ReadableStream | NodeJS.WritableStream | NodeJS.ReadWriteStream>,
    callback: (err: NodeJS.ErrnoException | null) => void,
  ): NodeJS.WritableStream;
  export function pipeline(
    stream1: NodeJS.ReadableStream,
    stream2: NodeJS.ReadWriteStream | NodeJS.WritableStream,
    ...rest: [
      ...streams: Array<NodeJS.ReadWriteStream | NodeJS.WritableStream>,
      callback: (err: NodeJS.ErrnoException | null) => void,
    ]
  ): NodeJS.WritableStream;

  /** Calls `callback` once `stream` has ended, finished or failed; returns a listener cleanup. */
  export function finished(
    stream: AnyStream,
    options: FinishedOptions,
    callback: (err?: NodeJS.ErrnoException | null) => void,
  ): () => void;
  export function finished(stream: AnyStream, callback: (err?: NodeJS.ErrnoException | null) => void): () => void;

  // Utilities.

  /** Destroys `stream` with an AbortError when `signal` aborts. */
  export function addAbortSignal<T extends AnyStream>(signal: NodeJS.AbortSignalLike, stream: T): T;
  /** Chains `streams` into one Duplex that writes to the first and reads from the last. */
  export function compose(
    ...streams: Array<
      | Stream
      | NodeJS.ReadableStream
      | NodeJS.WritableStream
      | Iterable<any>
      | AsyncIterable<any>
      | ((source: any) => any)
      | WebReadableStream<any>
      | WebWritableStream<any>
    >
  ): Duplex;
  export function getDefaultHighWaterMark(objectMode: boolean): number;
  export function setDefaultHighWaterMark(objectMode: boolean, value: number): void;
  export function isErrored(stream: AnyStream): boolean;
  export function isReadable(stream: NodeJS.ReadableStream | WebReadableStream<any>): boolean;
  export function isWritable(stream: NodeJS.WritableStream | WebWritableStream<any>): boolean;
  export function isDestroyed(stream: AnyStream): boolean;

  export const promises: Omit<typeof import("node:stream/promises"), "default">;
  export const consumers: Omit<typeof import("node:stream/consumers"), "default">;

  /** The module itself is the legacy Stream class, carrying every export. */
  const stream: typeof Stream & Omit<typeof import("node:stream"), "default">;
  export default stream;
}

declare module "stream" {
  export * from "node:stream";
  export { default } from "node:stream";
}

// ---------------------------------------------------------------------------
// node:stream/promises
// ---------------------------------------------------------------------------

declare module "node:stream/promises" {
  import type {
    AnyStream,
    FinishedOptions,
    PipelineDestination,
    PipelineOptions,
    PipelinePromise,
    PipelineSource,
    PipelineTransform,
  } from "node:stream";

  export function pipeline<A extends PipelineSource<any>, B extends PipelineDestination<A, any>>(
    source: A,
    destination: B,
    options?: PipelineOptions,
  ): PipelinePromise<B>;
  export function pipeline<
    A extends PipelineSource<any>,
    T1 extends PipelineTransform<A, any>,
    B extends PipelineDestination<T1, any>,
  >(source: A, transform1: T1, destination: B, options?: PipelineOptions): PipelinePromise<B>;
  export function pipeline<
    A extends PipelineSource<any>,
    T1 extends PipelineTransform<A, any>,
    T2 extends PipelineTransform<T1, any>,
    B extends PipelineDestination<T2, any>,
  >(source: A, transform1: T1, transform2: T2, destination: B, options?: PipelineOptions): PipelinePromise<B>;
  export function pipeline<
    A extends PipelineSource<any>,
    T1 extends PipelineTransform<A, any>,
    T2 extends PipelineTransform<T1, any>,
    T3 extends PipelineTransform<T2, any>,
    B extends PipelineDestination<T3, any>,
  >(
    source: A,
    transform1: T1,
    transform2: T2,
    transform3: T3,
    destination: B,
    options?: PipelineOptions,
  ): PipelinePromise<B>;
  export function pipeline(
    streams: ReadonlyArray<NodeJS.ReadableStream | NodeJS.WritableStream | NodeJS.ReadWriteStream>,
    options?: PipelineOptions,
  ): Promise<void>;
  export function pipeline(
    stream1: NodeJS.ReadableStream,
    stream2: NodeJS.ReadWriteStream | NodeJS.WritableStream,
    ...streams: Array<NodeJS.ReadWriteStream | NodeJS.WritableStream | PipelineOptions>
  ): Promise<void>;

  export function finished(stream: AnyStream, options?: FinishedOptions): Promise<void>;

  const promises: {
    pipeline: typeof pipeline;
    finished: typeof finished;
  };
  export default promises;
}

declare module "stream/promises" {
  export * from "node:stream/promises";
  export { default } from "node:stream/promises";
}

// ---------------------------------------------------------------------------
// node:stream/consumers
// ---------------------------------------------------------------------------

declare module "node:stream/consumers" {
  import type { ReadableStream as WebReadableStream } from "node:stream/web";

  /** The Blob that `blob()` resolves to. */
  export interface Blob {
    readonly size: number;
    readonly type: string;
    arrayBuffer(): Promise<ArrayBuffer>;
    bytes(): Promise<Uint8Array<ArrayBuffer>>;
    text(): Promise<string>;
    slice(start?: number, end?: number, type?: string): Blob;
    stream(): WebReadableStream<Uint8Array<ArrayBuffer>>;
  }

  /** Anything the consumers drain: Node.js and WHATWG streams and async iterables. */
  export type ConsumerSource = NodeJS.ReadableStream | WebReadableStream<any> | AsyncIterable<any>;

  export function arrayBuffer(stream: ConsumerSource): Promise<ArrayBuffer>;
  export function blob(stream: ConsumerSource): Promise<Blob>;
  export function buffer(stream: ConsumerSource): Promise<Buffer<ArrayBuffer>>;
  /** Parses the UTF-8 text of `stream` as JSON. */
  export function json(stream: ConsumerSource): Promise<unknown>;
  export function text(stream: ConsumerSource): Promise<string>;

  const consumers: {
    arrayBuffer: typeof arrayBuffer;
    blob: typeof blob;
    buffer: typeof buffer;
    json: typeof json;
    text: typeof text;
  };
  export default consumers;
}

declare module "stream/consumers" {
  export * from "node:stream/consumers";
  export { default } from "node:stream/consumers";
}

// ---------------------------------------------------------------------------
// node:http
// ---------------------------------------------------------------------------

declare module "node:http" {
  import { EventEmitter } from "node:events";
  import { Duplex, Readable, Writable, ReadableEventMap, WritableEventMap } from "node:stream";
  import { URL } from "node:url";

  /** The connection under a request (a net.Socket in Node.js). */
  interface Socket extends Duplex {
    readonly remoteAddress?: string | undefined;
    readonly remoteFamily?: string | undefined;
    readonly remotePort?: number | undefined;
    readonly localAddress?: string | undefined;
    readonly localPort?: number | undefined;
    readonly bytesRead: number;
    readonly bytesWritten: number;
    readonly connecting: boolean;
    readonly pending: boolean;
    readonly timeout?: number | undefined;
    setTimeout(timeout: number, callback?: () => void): this;
    setNoDelay(noDelay?: boolean): this;
    setKeepAlive(enable?: boolean, initialDelay?: number): this;
    address(): AddressInfo | {};
    ref(): this;
    unref(): this;
  }

  interface AddressInfo {
    address: string;
    family: string;
    port: number;
  }

  interface ListenOptions extends NodeJS.Abortable {
    port?: number | undefined;
    host?: string | undefined;
    backlog?: number | undefined;
    path?: string | undefined;
    exclusive?: boolean | undefined;
    readableAll?: boolean | undefined;
    writableAll?: boolean | undefined;
    ipv6Only?: boolean | undefined;
    reusePort?: boolean | undefined;
  }

  type LookupFunction = (
    hostname: string,
    options: { family?: number | undefined; all?: boolean | undefined; hints?: number | undefined },
    callback: (err: NodeJS.ErrnoException | null, address: string | Array<{ address: string; family: number }>, family?: number) => void,
  ) => void;

  // Headers.

  export interface IncomingHttpHeaders extends NodeJS.Dict<string | string[]> {
    accept?: string | undefined;
    "accept-encoding"?: string | undefined;
    "accept-language"?: string | undefined;
    "accept-patch"?: string | undefined;
    "accept-ranges"?: string | undefined;
    "access-control-allow-credentials"?: string | undefined;
    "access-control-allow-headers"?: string | undefined;
    "access-control-allow-methods"?: string | undefined;
    "access-control-allow-origin"?: string | undefined;
    "access-control-expose-headers"?: string | undefined;
    "access-control-max-age"?: string | undefined;
    "access-control-request-headers"?: string | undefined;
    "access-control-request-method"?: string | undefined;
    age?: string | undefined;
    allow?: string | undefined;
    "alt-svc"?: string | undefined;
    authorization?: string | undefined;
    "cache-control"?: string | undefined;
    connection?: string | undefined;
    "content-disposition"?: string | undefined;
    "content-encoding"?: string | undefined;
    "content-language"?: string | undefined;
    "content-length"?: string | undefined;
    "content-location"?: string | undefined;
    "content-range"?: string | undefined;
    "content-type"?: string | undefined;
    cookie?: string | undefined;
    date?: string | undefined;
    etag?: string | undefined;
    expect?: string | undefined;
    expires?: string | undefined;
    forwarded?: string | undefined;
    from?: string | undefined;
    host?: string | undefined;
    "if-match"?: string | undefined;
    "if-modified-since"?: string | undefined;
    "if-none-match"?: string | undefined;
    "if-unmodified-since"?: string | undefined;
    "last-modified"?: string | undefined;
    location?: string | undefined;
    origin?: string | undefined;
    pragma?: string | undefined;
    "proxy-authenticate"?: string | undefined;
    "proxy-authorization"?: string | undefined;
    "public-key-pins"?: string | undefined;
    range?: string | undefined;
    referer?: string | undefined;
    "retry-after"?: string | undefined;
    "sec-websocket-accept"?: string | undefined;
    "sec-websocket-extensions"?: string | undefined;
    "sec-websocket-key"?: string | undefined;
    "sec-websocket-protocol"?: string | undefined;
    "sec-websocket-version"?: string | undefined;
    "set-cookie"?: string[] | undefined;
    "strict-transport-security"?: string | undefined;
    tk?: string | undefined;
    trailer?: string | undefined;
    "transfer-encoding"?: string | undefined;
    upgrade?: string | undefined;
    "user-agent"?: string | undefined;
    vary?: string | undefined;
    via?: string | undefined;
    warning?: string | undefined;
    "www-authenticate"?: string | undefined;
  }

  export type OutgoingHttpHeader = number | string | string[];

  export interface OutgoingHttpHeaders extends NodeJS.Dict<OutgoingHttpHeader> {
    accept?: string | string[] | undefined;
    "accept-charset"?: string | string[] | undefined;
    "accept-encoding"?: string | string[] | undefined;
    "accept-language"?: string | string[] | undefined;
    "accept-ranges"?: string | undefined;
    "access-control-allow-credentials"?: string | undefined;
    "access-control-allow-headers"?: string | undefined;
    "access-control-allow-methods"?: string | undefined;
    "access-control-allow-origin"?: string | undefined;
    "access-control-expose-headers"?: string | undefined;
    "access-control-max-age"?: string | undefined;
    "access-control-request-headers"?: string | undefined;
    "access-control-request-method"?: string | undefined;
    age?: string | undefined;
    allow?: string | undefined;
    authorization?: string | undefined;
    "cache-control"?: string | undefined;
    "cdn-cache-control"?: string | undefined;
    connection?: string | string[] | undefined;
    "content-disposition"?: string | undefined;
    "content-encoding"?: string | undefined;
    "content-language"?: string | undefined;
    "content-length"?: string | number | undefined;
    "content-location"?: string | undefined;
    "content-range"?: string | undefined;
    "content-security-policy"?: string | undefined;
    "content-security-policy-report-only"?: string | undefined;
    "content-type"?: string | undefined;
    cookie?: string | string[] | undefined;
    dav?: string | string[] | undefined;
    dnt?: string | undefined;
    date?: string | undefined;
    etag?: string | undefined;
    expect?: string | undefined;
    expires?: string | undefined;
    forwarded?: string | undefined;
    from?: string | undefined;
    host?: string | undefined;
    "if-match"?: string | undefined;
    "if-modified-since"?: string | undefined;
    "if-none-match"?: string | undefined;
    "if-range"?: string | undefined;
    "if-unmodified-since"?: string | undefined;
    "last-modified"?: string | undefined;
    link?: string | string[] | undefined;
    location?: string | undefined;
    "max-forwards"?: string | undefined;
    origin?: string | undefined;
    pragma?: string | string[] | undefined;
    "proxy-authenticate"?: string | string[] | undefined;
    "proxy-authorization"?: string | undefined;
    "public-key-pins"?: string | undefined;
    "public-key-pins-report-only"?: string | undefined;
    range?: string | undefined;
    referer?: string | undefined;
    "referrer-policy"?: string | undefined;
    refresh?: string | undefined;
    "retry-after"?: string | undefined;
    "sec-websocket-accept"?: string | undefined;
    "sec-websocket-extensions"?: string | string[] | undefined;
    "sec-websocket-key"?: string | undefined;
    "sec-websocket-protocol"?: string | string[] | undefined;
    "sec-websocket-version"?: string | undefined;
    server?: string | undefined;
    "set-cookie"?: string | string[] | undefined;
    "strict-transport-security"?: string | undefined;
    te?: string | undefined;
    trailer?: string | undefined;
    "transfer-encoding"?: string | undefined;
    "user-agent"?: string | undefined;
    upgrade?: string | undefined;
    "upgrade-insecure-requests"?: string | undefined;
    vary?: string | undefined;
    via?: string | string[] | undefined;
    warning?: string | undefined;
    "www-authenticate"?: string | string[] | undefined;
    "x-content-type-options"?: string | undefined;
    "x-dns-prefetch-control"?: string | undefined;
    "x-frame-options"?: string | undefined;
    "x-xss-protection"?: string | undefined;
  }

  /** What `setHeaders` accepts besides a Map: anything with Headers' `forEach`. */
  interface HeadersLike {
    forEach(callback: (value: string, name: string, headers: any) => void): void;
  }

  // Options.

  export interface ClientRequestArgs extends NodeJS.Abortable {
    _defaultAgent?: Agent | undefined;
    /** An Agent, or false for a fresh connection per request. */
    agent?: Agent | boolean | undefined;
    auth?: string | null | undefined;
    createConnection?: ((options: ClientRequestArgs, oncreate: (err: Error | null, socket: Duplex) => void) => Duplex | null | undefined) | undefined;
    defaultPort?: number | string | undefined;
    family?: number | undefined;
    headers?: OutgoingHttpHeaders | readonly string[] | undefined;
    hints?: number | undefined;
    host?: string | null | undefined;
    hostname?: string | null | undefined;
    insecureHTTPParser?: boolean | undefined;
    localAddress?: string | undefined;
    localPort?: number | undefined;
    lookup?: LookupFunction | undefined;
    maxHeaderSize?: number | undefined;
    method?: string | undefined;
    path?: string | null | undefined;
    port?: number | string | null | undefined;
    protocol?: string | null | undefined;
    setDefaultHeaders?: boolean | undefined;
    setHost?: boolean | undefined;
    socketPath?: string | undefined;
    timeout?: number | undefined;
    uniqueHeaders?: Array<string | string[]> | undefined;
    joinDuplicateHeaders?: boolean | undefined;
  }

  export interface RequestOptions extends ClientRequestArgs {}

  export interface AgentOptions {
    /** Keep idle sockets for reuse. Defaults to false. */
    keepAlive?: boolean | undefined;
    keepAliveMsecs?: number | undefined;
    maxSockets?: number | undefined;
    maxTotalSockets?: number | undefined;
    maxFreeSockets?: number | undefined;
    timeout?: number | undefined;
    scheduling?: "fifo" | "lifo" | undefined;
  }

  export interface ServerOptions {
    IncomingMessage?: typeof IncomingMessage | undefined;
    ServerResponse?: typeof ServerResponse | undefined;
    requestTimeout?: number | undefined;
    headersTimeout?: number | undefined;
    keepAliveTimeout?: number | undefined;
    connectionsCheckingInterval?: number | undefined;
    highWaterMark?: number | undefined;
    insecureHTTPParser?: boolean | undefined;
    maxHeaderSize?: number | undefined;
    noDelay?: boolean | undefined;
    keepAlive?: boolean | undefined;
    keepAliveInitialDelay?: number | undefined;
    joinDuplicateHeaders?: boolean | undefined;
    uniqueHeaders?: Array<string | string[]> | undefined;
    rejectNonStandardBodyWrites?: boolean | undefined;
    requireHostHeader?: boolean | undefined;
  }

  export type RequestListener = (request: IncomingMessage, response: ServerResponse) => void;

  export interface InformationEvent {
    statusCode: number;
    statusMessage: string;
    httpVersion: string;
    httpVersionMajor: number;
    httpVersionMinor: number;
    headers: IncomingHttpHeaders;
    rawHeaders: string[];
  }

  // Event maps.

  export interface ServerEventMap {
    close: [];
    connection: [socket: Socket];
    error: [err: Error];
    listening: [];
    request: [request: IncomingMessage, response: ServerResponse];
    checkContinue: [request: IncomingMessage, response: ServerResponse];
    checkExpectation: [request: IncomingMessage, response: ServerResponse];
    clientError: [err: Error, socket: Duplex];
    connect: [request: IncomingMessage, socket: Duplex, head: Buffer];
    upgrade: [request: IncomingMessage, socket: Duplex, head: Buffer];
    dropRequest: [request: IncomingMessage, socket: Duplex];
  }

  export interface IncomingMessageEventMap extends ReadableEventMap {
    aborted: [];
  }

  export interface ClientRequestEventMap extends WritableEventMap {
    abort: [];
    connect: [response: IncomingMessage, socket: Socket, head: Buffer];
    continue: [];
    information: [info: InformationEvent];
    response: [response: IncomingMessage];
    socket: [socket: Socket];
    timeout: [];
    upgrade: [response: IncomingMessage, socket: Socket, head: Buffer];
  }

  // Classes.

  export class Agent extends EventEmitter {
    constructor(options?: AgentOptions);
    maxFreeSockets: number;
    maxSockets: number;
    maxTotalSockets: number;
    readonly freeSockets: NodeJS.ReadOnlyDict<Socket[]>;
    readonly sockets: NodeJS.ReadOnlyDict<Socket[]>;
    readonly requests: NodeJS.ReadOnlyDict<IncomingMessage[]>;
    /** The key under which sockets for `options` are pooled. */
    getName(options?: ClientRequestArgs): string;
    destroy(): void;
  }

  export class IncomingMessage extends Readable {
    constructor(socket: Socket);
    /** @deprecated Listen for "close" and check `complete` instead. */
    aborted: boolean;
    httpVersion: string;
    httpVersionMajor: number;
    httpVersionMinor: number;
    /** Whether the whole message was received. */
    complete: boolean;
    /** @deprecated Use `socket`. */
    connection: Socket;
    socket: Socket;
    headers: IncomingHttpHeaders;
    headersDistinct: NodeJS.Dict<string[]>;
    rawHeaders: string[];
    trailers: NodeJS.Dict<string>;
    trailersDistinct: NodeJS.Dict<string[]>;
    rawTrailers: string[];
    /** Request only. */
    method?: string | undefined;
    /** Request only: the request target, such as "/path?query". */
    url?: string | undefined;
    /** Response only. */
    statusCode?: number | undefined;
    /** Response only. */
    statusMessage?: string | undefined;
    setTimeout(msecs: number, callback?: () => void): this;

    addListener<K extends keyof IncomingMessageEventMap>(event: K, listener: (...args: IncomingMessageEventMap[K]) => void): this;
    addListener(event: string | symbol, listener: (...args: any[]) => void): this;
    on<K extends keyof IncomingMessageEventMap>(event: K, listener: (...args: IncomingMessageEventMap[K]) => void): this;
    on(event: string | symbol, listener: (...args: any[]) => void): this;
    once<K extends keyof IncomingMessageEventMap>(event: K, listener: (...args: IncomingMessageEventMap[K]) => void): this;
    once(event: string | symbol, listener: (...args: any[]) => void): this;
  }

  export class OutgoingMessage<Request extends IncomingMessage = IncomingMessage> extends Writable {
    constructor();
    readonly req: Request;
    chunkedEncoding: boolean;
    shouldKeepAlive: boolean;
    useChunkedEncodingByDefault: boolean;
    sendDate: boolean;
    /** @deprecated Use `writableEnded`. */
    finished: boolean;
    readonly headersSent: boolean;
    /** @deprecated Use `socket`. */
    readonly connection: Socket | null;
    readonly socket: Socket | null;
    setTimeout(msecs: number, callback?: () => void): this;
    setHeader(name: string, value: number | string | readonly string[]): this;
    setHeaders(headers: HeadersLike | Map<string, number | string | readonly string[]>): this;
    appendHeader(name: string, value: string | readonly string[]): this;
    getHeader(name: string): number | string | string[] | undefined;
    getHeaders(): OutgoingHttpHeaders;
    getHeaderNames(): string[];
    hasHeader(name: string): boolean;
    removeHeader(name: string): void;
    addTrailers(headers: OutgoingHttpHeaders | ReadonlyArray<[string, string]>): void;
    flushHeaders(): void;
  }

  export class ServerResponse<Request extends IncomingMessage = IncomingMessage> extends OutgoingMessage<Request> {
    constructor(req: Request);
    statusCode: number;
    statusMessage: string;
    /** Check that the body length matches Content-Length. */
    strictContentLength: boolean;
    assignSocket(socket: Socket): void;
    detachSocket(socket: Socket): void;
    writeContinue(callback?: () => void): void;
    writeEarlyHints(hints: Record<string, string | string[]>, callback?: () => void): void;
    writeHead(
      statusCode: number,
      statusMessage?: string,
      headers?: OutgoingHttpHeaders | OutgoingHttpHeader[],
    ): this;
    writeHead(statusCode: number, headers?: OutgoingHttpHeaders | OutgoingHttpHeader[]): this;
    writeProcessing(): void;
  }

  export class ClientRequest extends OutgoingMessage {
    constructor(url: string | URL | ClientRequestArgs, callback?: (response: IncomingMessage) => void);
    /** @deprecated Check `destroyed`. */
    aborted: boolean;
    host: string;
    protocol: string;
    /** Whether the request went over a reused keep-alive socket. */
    reusedSocket: boolean;
    maxHeadersCount: number;
    method: string;
    path: string;
    /** @deprecated Use `destroy()`. */
    abort(): void;
    onSocket(socket: Socket): void;
    setTimeout(timeout: number, callback?: () => void): this;
    setNoDelay(noDelay?: boolean): void;
    setSocketKeepAlive(enable?: boolean, initialDelay?: number): void;
    getRawHeaderNames(): string[];

    addListener<K extends keyof ClientRequestEventMap>(event: K, listener: (...args: ClientRequestEventMap[K]) => void): this;
    addListener(event: string | symbol, listener: (...args: any[]) => void): this;
    on<K extends keyof ClientRequestEventMap>(event: K, listener: (...args: ClientRequestEventMap[K]) => void): this;
    on(event: string | symbol, listener: (...args: any[]) => void): this;
    once<K extends keyof ClientRequestEventMap>(event: K, listener: (...args: ClientRequestEventMap[K]) => void): this;
    once(event: string | symbol, listener: (...args: any[]) => void): this;
  }

  export class Server extends EventEmitter {
    constructor(requestListener?: RequestListener);
    constructor(options: ServerOptions, requestListener?: RequestListener);

    listening: boolean;
    maxConnections: number;
    maxHeadersCount: number | null;
    maxRequestsPerSocket: number | null;
    timeout: number;
    headersTimeout: number;
    keepAliveTimeout: number;
    requestTimeout: number;

    listen(port?: number, hostname?: string, backlog?: number, listeningListener?: () => void): this;
    listen(port?: number, hostname?: string, listeningListener?: () => void): this;
    listen(port?: number, backlog?: number, listeningListener?: () => void): this;
    listen(port?: number, listeningListener?: () => void): this;
    listen(path: string, backlog?: number, listeningListener?: () => void): this;
    listen(path: string, listeningListener?: () => void): this;
    listen(options: ListenOptions, listeningListener?: () => void): this;
    close(callback?: (err?: Error) => void): this;
    closeAllConnections(): void;
    closeIdleConnections(): void;
    address(): AddressInfo | string | null;
    getConnections(callback: (error: Error | null, count: number) => void): this;
    setTimeout(msecs?: number, callback?: (socket: Socket) => void): this;
    setTimeout(callback: (socket: Socket) => void): this;
    ref(): this;
    unref(): this;

    /**
     * Offscript: dispatches a host Web `Request` directly to this server's
     * `'request'` listeners and resolves to its Web `Response`, without a TCP
     * socket.
     */
    handleFetch(
      request: unknown,
      info?: {
        remoteAddress?: string;
        remotePort?: number;
        remoteFamily?: string;
        encrypted?: boolean;
      },
    ): Promise<FetchResponseLike>;

    addListener<K extends keyof ServerEventMap>(event: K, listener: (...args: ServerEventMap[K]) => void): this;
    addListener(event: string | symbol, listener: (...args: any[]) => void): this;
    on<K extends keyof ServerEventMap>(event: K, listener: (...args: ServerEventMap[K]) => void): this;
    on(event: string | symbol, listener: (...args: any[]) => void): this;
    once<K extends keyof ServerEventMap>(event: K, listener: (...args: ServerEventMap[K]) => void): this;
    once(event: string | symbol, listener: (...args: any[]) => void): this;
  }

  export interface FetchHeadersLike {
    get(name: string): string | null;
    has(name: string): boolean;
    getSetCookie?(): string[];
    forEach(callback: (value: string, key: string) => void): void;
    entries?(): IterableIterator<[string, string]>;
    [Symbol.iterator]?(): IterableIterator<[string, string]>;
  }

  export interface FetchResponseLike {
    readonly status: number;
    readonly statusText?: string;
    readonly ok: boolean;
    readonly headers: FetchHeadersLike;
    readonly body: unknown;
    readonly bodyUsed: boolean;
    text(): Promise<string>;
    json(): Promise<any>;
    arrayBuffer?(): Promise<ArrayBuffer>;
    bytes?(): Promise<Uint8Array>;
  }

  // Functions and constants.

  export const METHODS: string[];
  export const STATUS_CODES: {
    [errorCode: number]: string | undefined;
    [errorCode: string]: string | undefined;
  };
  /** The largest accepted header block, in bytes. */
  export const maxHeaderSize: number;
  export let globalAgent: Agent;

  export function createServer(requestListener?: RequestListener): Server;
  export function createServer(options: ServerOptions, requestListener?: RequestListener): Server;

  export function request(
    options: RequestOptions | string | URL,
    callback?: (response: IncomingMessage) => void,
  ): ClientRequest;
  export function request(
    url: string | URL,
    options: RequestOptions,
    callback?: (response: IncomingMessage) => void,
  ): ClientRequest;

  /** Like `request`, with method GET, and ends the request. */
  export function get(
    options: RequestOptions | string | URL,
    callback?: (response: IncomingMessage) => void,
  ): ClientRequest;
  export function get(
    url: string | URL,
    options: RequestOptions,
    callback?: (response: IncomingMessage) => void,
  ): ClientRequest;

  /** Throws a TypeError with code ERR_INVALID_HTTP_TOKEN for an invalid name. */
  export function validateHeaderName(name: string, label?: string): void;
  /** Throws ERR_HTTP_INVALID_HEADER_VALUE or ERR_INVALID_CHAR for an invalid value. */
  export function validateHeaderValue(name: string, value: unknown): void;
  const WebSocket_: typeof WebSocket;
  export { WebSocket_ as WebSocket };
  export const CloseEvent: unknown;
  export const MessageEvent: unknown;
  export function setGlobalProxyFromEnv(): () => void;

  const http: Omit<typeof import("node:http"), "default">;
  export default http;
}

declare module "http" {
  export * from "node:http";
  export { default } from "node:http";
}

// ---------------------------------------------------------------------------
// node:https
// ---------------------------------------------------------------------------

declare module "node:https" {
  import * as http from "node:http";
  import { URL } from "node:url";

  type PEM = string | Buffer;

  /** TLS credentials and parameters, as tls.createSecureContext takes them. */
  interface SecureContextOptions {
    ca?: PEM | PEM[] | undefined;
    cert?: PEM | PEM[] | undefined;
    key?: PEM | Array<PEM | { pem: PEM; passphrase?: string | undefined }> | undefined;
    pfx?: PEM | Array<PEM | { buf: PEM; passphrase?: string | undefined }> | undefined;
    passphrase?: string | undefined;
    ciphers?: string | undefined;
    ecdhCurve?: string | undefined;
    honorCipherOrder?: boolean | undefined;
    minVersion?: "TLSv1.3" | "TLSv1.2" | "TLSv1.1" | "TLSv1" | undefined;
    maxVersion?: "TLSv1.3" | "TLSv1.2" | "TLSv1.1" | "TLSv1" | undefined;
    sessionIdContext?: string | undefined;
    sigalgs?: string | undefined;
  }

  interface TlsServerOptions extends SecureContextOptions {
    ALPNProtocols?: string[] | Uint8Array[] | Uint8Array | undefined;
    handshakeTimeout?: number | undefined;
    requestCert?: boolean | undefined;
    rejectUnauthorized?: boolean | undefined;
    sessionTimeout?: number | undefined;
    ticketKeys?: Buffer | undefined;
  }

  interface TlsConnectOptions extends SecureContextOptions {
    ALPNProtocols?: string[] | Uint8Array[] | Uint8Array | undefined;
    checkServerIdentity?: ((hostname: string, cert: object) => Error | undefined) | undefined;
    rejectUnauthorized?: boolean | undefined;
    servername?: string | undefined;
    session?: Buffer | undefined;
  }

  export type ServerOptions = http.ServerOptions & TlsServerOptions;

  export type RequestOptions = http.RequestOptions & TlsConnectOptions;

  export interface AgentOptions extends http.AgentOptions, TlsConnectOptions {
    maxCachedSessions?: number | undefined;
  }

  export class Agent extends http.Agent {
    constructor(options?: AgentOptions);
    options: AgentOptions;
  }

  // As in Node.js, not an http.Server at run time, but it has every member of one.
  export interface Server extends http.Server {}
  export class Server {
    constructor(requestListener?: http.RequestListener);
    constructor(options: ServerOptions, requestListener?: http.RequestListener);
  }

  export let globalAgent: Agent;

  export function createServer(requestListener?: http.RequestListener): Server;
  export function createServer(options: ServerOptions, requestListener?: http.RequestListener): Server;

  export function request(
    options: RequestOptions | string | URL,
    callback?: (response: http.IncomingMessage) => void,
  ): http.ClientRequest;
  export function request(
    url: string | URL,
    options: RequestOptions,
    callback?: (response: http.IncomingMessage) => void,
  ): http.ClientRequest;

  export function get(
    options: RequestOptions | string | URL,
    callback?: (response: http.IncomingMessage) => void,
  ): http.ClientRequest;
  export function get(
    url: string | URL,
    options: RequestOptions,
    callback?: (response: http.IncomingMessage) => void,
  ): http.ClientRequest;

  const https: Omit<typeof import("node:https"), "default">;
  export default https;
}

declare module "https" {
  export * from "node:https";
  export { default } from "node:https";
}


// ============================================================================
// Milestone 4 — Virtual Host I/O Modules:
// node:net, node:tls, node:dns, node:dns/promises, node:fs, node:fs/promises
// ============================================================================

declare module "node:net" {
  import { Duplex, DuplexOptions } from "node:stream";
  import { EventEmitter } from "node:events";

  export type IPVersion = "ipv4" | "ipv6";

  export interface AddressInfo {
    address: string;
    family: string;
    port: number;
  }

  export interface SocketConstructorOpts extends DuplexOptions {
    fd?: number | undefined;
    allowHalfOpen?: boolean | undefined;
    readable?: boolean | undefined;
    writable?: boolean | undefined;
    signal?: NodeJS.AbortSignalLike | undefined;
  }

  export interface TcpSocketConnectOpts {
    port: number;
    host?: string | undefined;
    localAddress?: string | undefined;
    localPort?: number | undefined;
    family?: number | undefined;
    hints?: number | undefined;
    noDelay?: boolean | undefined;
    keepAlive?: boolean | undefined;
    keepAliveInitialDelay?: number | undefined;
    timeout?: number | undefined;
    signal?: NodeJS.AbortSignalLike | undefined;
  }

  export interface IpcSocketConnectOpts {
    path: string;
  }

  export type SocketConnectOpts = TcpSocketConnectOpts | IpcSocketConnectOpts;
  export type NetConnectOpts = (TcpSocketConnectOpts & SocketConstructorOpts) | (IpcSocketConnectOpts & SocketConstructorOpts);

  export class Socket extends Duplex {
    constructor(options?: SocketConstructorOpts);
    readonly connecting: boolean;
    readonly pending: boolean;
    readonly readyState: "opening" | "open" | "readOnly" | "writeOnly" | "closed";
    readonly bytesRead: number;
    readonly bytesWritten: number;
    readonly bufferSize: number;
    readonly remoteAddress: string | undefined;
    readonly remotePort: number | undefined;
    readonly remoteFamily: string | undefined;
    readonly localAddress: string | undefined;
    readonly localPort: number | undefined;
    readonly timeout: number | undefined;
    readonly autoSelectFamilyAttemptedAddresses: string[];
    address(): AddressInfo | {};
    connect(options: SocketConnectOpts, connectionListener?: () => void): this;
    connect(port: number, host: string, connectionListener?: () => void): this;
    connect(port: number, connectionListener?: () => void): this;
    connect(path: string, connectionListener?: () => void): this;
    setNoDelay(noDelay?: boolean): this;
    setKeepAlive(enable?: boolean, initialDelay?: number): this;
    setTimeout(timeout: number, callback?: () => void): this;
    ref(): this;
    unref(): this;
    resetAndDestroy(): this;
    destroySoon(): this;
  }

  export { Socket as Stream };

  export interface ServerOpts {
    allowHalfOpen?: boolean | undefined;
    pauseOnConnect?: boolean | undefined;
    noDelay?: boolean | undefined;
    keepAlive?: boolean | undefined;
    keepAliveInitialDelay?: number | undefined;
  }

  export class Server extends EventEmitter {
    constructor(connectionListener?: (socket: Socket) => void);
    constructor(options?: ServerOpts, connectionListener?: (socket: Socket) => void);
    listening: boolean;
    maxConnections: number | undefined;
    listen(port?: number, hostname?: string, backlog?: number, listeningListener?: () => void): this;
    listen(port?: number, hostname?: string, listeningListener?: () => void): this;
    listen(port?: number, listeningListener?: () => void): this;
    listen(options: { port?: number | undefined; host?: string | undefined; path?: string | undefined }, listeningListener?: () => void): this;
    address(): AddressInfo | string | null;
    close(callback?: (err?: Error) => void): this;
    getConnections(cb: (error: Error | null, count: number) => void): void;
    ref(): this;
    unref(): this;
  }

  export interface SocketAddressInitOptions {
    address?: string | undefined;
    family?: IPVersion | undefined;
    port?: number | undefined;
    flowlabel?: number | undefined;
  }

  export class SocketAddress {
    constructor(options?: SocketAddressInitOptions);
    readonly address: string;
    readonly family: IPVersion;
    readonly port: number;
    readonly flowlabel: number;
  }

  export class BlockList {
    constructor();
    addAddress(address: string | SocketAddress, type?: IPVersion): void;
    check(address: string | SocketAddress, type?: IPVersion): boolean;
    readonly rules: string[];
  }

  export function connect(options: NetConnectOpts, connectionListener?: () => void): Socket;
  export function connect(port: number, host?: string, connectionListener?: () => void): Socket;
  export function connect(path: string, connectionListener?: () => void): Socket;
  export const createConnection: typeof connect;
  export function createServer(connectionListener?: (socket: Socket) => void): Server;
  export function createServer(options?: ServerOpts, connectionListener?: (socket: Socket) => void): Server;
  export function isIP(input: string): 0 | 4 | 6;
  export function isIPv4(input: string): boolean;
  export function isIPv6(input: string): boolean;
  export function getDefaultAutoSelectFamily(): boolean;
  export function setDefaultAutoSelectFamily(value: boolean): void;
  export function getDefaultAutoSelectFamilyAttemptTimeout(): number;
  export function setDefaultAutoSelectFamilyAttemptTimeout(value: number): void;

  const net: Omit<typeof import("node:net"), "default">;
  export default net;
}

declare module "net" {
  export * from "node:net";
  export { default } from "node:net";
}

declare module "node:tls" {
  import { Socket } from "node:net";
  import { EventEmitter } from "node:events";

  export interface SecureContextOptions {
    ca?: string | Buffer | Array<string | Buffer> | undefined;
    cert?: string | Buffer | Array<string | Buffer> | undefined;
    key?: string | Buffer | Array<string | Buffer> | undefined;
    passphrase?: string | undefined;
    ciphers?: string | undefined;
    minVersion?: string | undefined;
    maxVersion?: string | undefined;
    ALPNProtocols?: string[] | Uint8Array | undefined;
  }

  export interface ConnectionOptions extends SecureContextOptions {
    host?: string | undefined;
    port?: number | undefined;
    socket?: Socket | undefined;
    servername?: string | undefined;
    rejectUnauthorized?: boolean | undefined;
    timeout?: number | undefined;
    signal?: NodeJS.AbortSignalLike | undefined;
  }

  export interface CipherNameAndProtocol {
    name: string;
    standardName: string;
    version: string;
  }

  export class SecureContext {
    constructor(options?: SecureContextOptions);
    readonly options: SecureContextOptions;
  }

  export class TLSSocket extends Socket {
    constructor(socket: Socket | null, options?: ConnectionOptions);
    readonly encrypted: true;
    authorized: boolean;
    authorizationError: Error | null;
    alpnProtocol: string | false;
    servername: string | null;
    getProtocol(): string | null;
    getCipher(): CipherNameAndProtocol;
    getPeerCertificate(detailed?: boolean): Record<string, unknown>;
    getCertificate(): Record<string, unknown>;
    getSession(): Buffer | undefined;
    isSessionReused(): boolean;
    setServername(name: string): void;
    setMaxSendFragment(size: number): boolean;
    renegotiate(options: Record<string, unknown>, callback: (err: Error | null) => void): boolean;
    getEphemeralKeyInfo(): Record<string, unknown>;
  }

  export class Server extends EventEmitter {
    constructor(secureConnectionListener?: (socket: TLSSocket) => void);
    constructor(options: SecureContextOptions, secureConnectionListener?: (socket: TLSSocket) => void);
    listening: boolean;
    listen(port?: number, hostname?: string, listeningListener?: () => void): this;
    close(callback?: (err?: Error) => void): this;
    address(): { address: string; family: string; port: number } | string | null;
  }

  export const CLIENT_RENEG_LIMIT: number;
  export const CLIENT_RENEG_WINDOW: number;
  export const DEFAULT_ECDH_CURVE: string;
  export const DEFAULT_MAX_VERSION: string;
  export const DEFAULT_MIN_VERSION: string;
  export const DEFAULT_CIPHERS: string;
  export const rootCertificates: readonly string[];
  export function createSecureContext(options?: SecureContextOptions): SecureContext;
  export function getCiphers(): string[];
  export function convertALPNProtocols(protocols: readonly string[] | string | NodeJS.ArrayBufferView, out: Record<string, unknown>): void;
  export function getCACertificates(type?: "default" | "system" | "bundled" | "extra"): string[];
  export function setDefaultCACertificates(certs: readonly string[]): void;
  export function getCertificateCompressionAlgorithms(): string[];
  export function checkServerIdentity(hostname: string, cert: Record<string, unknown>): Error | undefined;
  export function connect(options: ConnectionOptions, secureConnectListener?: () => void): TLSSocket;
  export function connect(port: number, host?: string, options?: ConnectionOptions, secureConnectListener?: () => void): TLSSocket;
  export function connect(port: number, options?: ConnectionOptions, secureConnectListener?: () => void): TLSSocket;
  export function createServer(secureConnectionListener?: (socket: TLSSocket) => void): Server;
  export function createServer(options: SecureContextOptions, secureConnectionListener?: (socket: TLSSocket) => void): Server;

  const tls: Omit<typeof import("node:tls"), "default">;
  export default tls;
}

declare module "tls" {
  export * from "node:tls";
  export { default } from "node:tls";
}

declare module "node:dns" {
  export interface LookupAddress {
    address: string;
    family: number;
  }

  export interface LookupOptions {
    family?: number | "IPv4" | "IPv6" | undefined;
    hints?: number | undefined;
    all?: boolean | undefined;
    verbatim?: boolean | undefined;
    order?: "ipv4first" | "ipv6first" | "verbatim" | undefined;
  }

  export interface LookupOneOptions extends LookupOptions {
    all?: false | undefined;
  }

  export interface LookupAllOptions extends LookupOptions {
    all: true;
  }

  export const ADDRCONFIG: number;
  export const V4MAPPED: number;
  export const ALL: number;

  export const NODATA: string;
  export const FORMERR: string;
  export const SERVFAIL: string;
  export const NOTFOUND: string;
  export const NOTIMP: string;
  export const REFUSED: string;
  export const BADQUERY: string;
  export const BADNAME: string;
  export const BADFAMILY: string;
  export const BADRESP: string;
  export const CONNREFUSED: string;
  export const TIMEOUT: string;
  export const EOF: string;
  export const FILE: string;
  export const NOMEM: string;
  export const DESTRUCTION: string;
  export const BADSTR: string;
  export const BADFLAGS: string;
  export const NONAME: string;
  export const BADHINTS: string;
  export const NOTINITIALIZED: string;
  export const LOADIPHLPAPI: string;
  export const ADDRGETNETWORKPARAMS: string;
  export const CANCELLED: string;

  export function lookup(
    hostname: string,
    callback: (err: NodeJS.ErrnoException | null, address: string, family: number) => void,
  ): void;
  export function lookup(
    hostname: string,
    family: number,
    callback: (err: NodeJS.ErrnoException | null, address: string, family: number) => void,
  ): void;
  export function lookup(
    hostname: string,
    options: LookupOneOptions,
    callback: (err: NodeJS.ErrnoException | null, address: string, family: number) => void,
  ): void;
  export function lookup(
    hostname: string,
    options: LookupAllOptions,
    callback: (err: NodeJS.ErrnoException | null, addresses: LookupAddress[]) => void,
  ): void;
  export function lookup(
    hostname: string,
    options: LookupOptions,
    callback: (err: NodeJS.ErrnoException | null, address: string | LookupAddress[], family?: number) => void,
  ): void;

  export function resolve(
    hostname: string,
    callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void,
  ): void;
  export function resolve(
    hostname: string,
    rrtype: string,
    callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void,
  ): void;
  export function resolve4(
    hostname: string,
    callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void,
  ): void;
  export function resolve6(
    hostname: string,
    callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void,
  ): void;
  export function lookupService(
    address: string,
    port: number,
    callback: (err: NodeJS.ErrnoException | null, hostname: string, service: string) => void,
  ): void;
  export function resolveAny(hostname: string, callback: (err: NodeJS.ErrnoException | null, records: unknown[]) => void): void;
  export function resolveCaa(hostname: string, callback: (err: NodeJS.ErrnoException | null, records: unknown[]) => void): void;
  export function resolveCname(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void): void;
  export function resolveMx(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: Array<{ exchange: string; priority: number }>) => void): void;
  export function resolveNaptr(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: unknown[]) => void): void;
  export function resolveNs(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void): void;
  export function resolvePtr(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void): void;
  export function resolveSoa(hostname: string, callback: (err: NodeJS.ErrnoException | null, address: Record<string, unknown>) => void): void;
  export function resolveSrv(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: Array<{ name: string; port: number; priority: number; weight: number }>) => void): void;
  export function resolveTlsa(hostname: string, callback: (err: NodeJS.ErrnoException | null, records: unknown[]) => void): void;
  export function resolveTxt(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: string[][]) => void): void;
  export function reverse(ip: string, callback: (err: NodeJS.ErrnoException | null, hostnames: string[]) => void): void;

  export class Resolver {
    constructor();
    getServers(): string[];
    setServers(servers: readonly string[]): void;
    resolve(hostname: string, rrtype: string, callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void): void;
    resolve4(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void): void;
    resolve6(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void): void;
    resolveAny(hostname: string, callback: (err: NodeJS.ErrnoException | null, records: unknown[]) => void): void;
    resolveCaa(hostname: string, callback: (err: NodeJS.ErrnoException | null, records: unknown[]) => void): void;
    resolveCname(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void): void;
    resolveMx(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: Array<{ exchange: string; priority: number }>) => void): void;
    resolveNaptr(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: unknown[]) => void): void;
    resolveNs(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void): void;
    resolvePtr(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: string[]) => void): void;
    resolveSoa(hostname: string, callback: (err: NodeJS.ErrnoException | null, address: Record<string, unknown>) => void): void;
    resolveSrv(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: Array<{ name: string; port: number; priority: number; weight: number }>) => void): void;
    resolveTlsa(hostname: string, callback: (err: NodeJS.ErrnoException | null, records: unknown[]) => void): void;
    resolveTxt(hostname: string, callback: (err: NodeJS.ErrnoException | null, addresses: string[][]) => void): void;
    reverse(ip: string, callback: (err: NodeJS.ErrnoException | null, hostnames: string[]) => void): void;
    cancel(): void;
  }

  export function getServers(): string[];
  export function setServers(servers: readonly string[]): void;
  export function getDefaultResultOrder(): "ipv4first" | "ipv6first" | "verbatim";
  export function setDefaultResultOrder(order: "ipv4first" | "ipv6first" | "verbatim"): void;

  export const promises: typeof import("node:dns/promises");

  const dns: Omit<typeof import("node:dns"), "default">;
  export default dns;
}

declare module "dns" {
  export * from "node:dns";
  export { default } from "node:dns";
}

declare module "node:dns/promises" {
  import { LookupAddress, LookupAllOptions, LookupOneOptions, LookupOptions } from "node:dns";

  export function lookup(hostname: string, options?: number | LookupOneOptions): Promise<LookupAddress>;
  export function lookup(hostname: string, options: LookupAllOptions): Promise<LookupAddress[]>;
  export function lookup(hostname: string, options?: number | LookupOptions): Promise<LookupAddress | LookupAddress[]>;
  export function lookupService(address: string, port: number): Promise<{ hostname: string; service: string }>;
  export function resolve(hostname: string, rrtype?: string): Promise<string[]>;
  export function resolve4(hostname: string): Promise<string[]>;
  export function resolve6(hostname: string): Promise<string[]>;
  export function resolveAny(hostname: string): Promise<unknown[]>;
  export function resolveCaa(hostname: string): Promise<unknown[]>;
  export function resolveCname(hostname: string): Promise<string[]>;
  export function resolveMx(hostname: string): Promise<Array<{ exchange: string; priority: number }>>;
  export function resolveNaptr(hostname: string): Promise<unknown[]>;
  export function resolveNs(hostname: string): Promise<string[]>;
  export function resolvePtr(hostname: string): Promise<string[]>;
  export function resolveSoa(hostname: string): Promise<Record<string, unknown>>;
  export function resolveSrv(hostname: string): Promise<Array<{ name: string; port: number; priority: number; weight: number }>>;
  export function resolveTlsa(hostname: string): Promise<unknown[]>;
  export function resolveTxt(hostname: string): Promise<string[][]>;
  export function reverse(ip: string): Promise<string[]>;

  export class Resolver {
    constructor();
    getServers(): string[];
    setServers(servers: readonly string[]): void;
    resolve(hostname: string, rrtype?: string): Promise<string[]>;
    resolve4(hostname: string): Promise<string[]>;
    resolve6(hostname: string): Promise<string[]>;
    resolveAny(hostname: string): Promise<unknown[]>;
    resolveCaa(hostname: string): Promise<unknown[]>;
    resolveCname(hostname: string): Promise<string[]>;
    resolveMx(hostname: string): Promise<Array<{ exchange: string; priority: number }>>;
    resolveNaptr(hostname: string): Promise<unknown[]>;
    resolveNs(hostname: string): Promise<string[]>;
    resolvePtr(hostname: string): Promise<string[]>;
    resolveSoa(hostname: string): Promise<Record<string, unknown>>;
    resolveSrv(hostname: string): Promise<Array<{ name: string; port: number; priority: number; weight: number }>>;
    resolveTlsa(hostname: string): Promise<unknown[]>;
    resolveTxt(hostname: string): Promise<string[][]>;
    reverse(ip: string): Promise<string[]>;
    cancel(): void;
  }

  export function getServers(): string[];
  export function setServers(servers: readonly string[]): void;
  export function getDefaultResultOrder(): "ipv4first" | "ipv6first" | "verbatim";
  export function setDefaultResultOrder(order: "ipv4first" | "ipv6first" | "verbatim"): void;

  const dnsPromises: Omit<typeof import("node:dns/promises"), "default">;
  export default dnsPromises;
}

declare module "dns/promises" {
  export * from "node:dns/promises";
  export { default } from "node:dns/promises";
}

declare module "node:fs" {
  import { Readable, Writable } from "node:stream";
  import { URL } from "node:url";

  export type PathLike = string | Buffer | URL;
  export type NoParamCallback = (err: NodeJS.ErrnoException | null) => void;

  export interface Stats {
    dev: number;
    ino: number;
    mode: number;
    nlink: number;
    uid: number;
    gid: number;
    rdev: number;
    size: number;
    blksize: number;
    blocks: number;
    atimeMs: number;
    mtimeMs: number;
    ctimeMs: number;
    birthtimeMs: number;
    atime: Date;
    mtime: Date;
    ctime: Date;
    birthtime: Date;
    isFile(): boolean;
    isDirectory(): boolean;
    isSymbolicLink(): boolean;
    isBlockDevice(): boolean;
    isCharacterDevice(): boolean;
    isFIFO(): boolean;
    isSocket(): boolean;
  }

  export interface Dirent<Name = string> {
    readonly name: Name;
    readonly parentPath: string;
    readonly path: string;
    isFile(): boolean;
    isDirectory(): boolean;
    isSymbolicLink(): boolean;
    isBlockDevice(): boolean;
    isCharacterDevice(): boolean;
    isFIFO(): boolean;
    isSocket(): boolean;
  }

  export interface MakeDirectoryOptions {
    recursive?: boolean | undefined;
    mode?: number | string | undefined;
  }

  export interface RmOptions {
    force?: boolean | undefined;
    recursive?: boolean | undefined;
    maxRetries?: number | undefined;
    retryDelay?: number | undefined;
  }

  export interface StatSyncOptions {
    bigint?: boolean | undefined;
    throwIfNoEntry?: boolean | undefined;
  }

  export interface WriteFileOptions {
    encoding?: BufferEncoding | null | undefined;
    mode?: number | string | undefined;
    flag?: string | undefined;
    signal?: NodeJS.AbortSignalLike | undefined;
  }

  export interface ReadStreamOptions {
    flags?: string | undefined;
    encoding?: BufferEncoding | undefined;
    start?: number | undefined;
    end?: number | undefined;
    highWaterMark?: number | undefined;
    autoDestroy?: boolean | undefined;
    emitClose?: boolean | undefined;
    signal?: NodeJS.AbortSignalLike | undefined;
  }

  export interface WriteStreamOptions {
    flags?: string | undefined;
    encoding?: BufferEncoding | undefined;
    highWaterMark?: number | undefined;
    autoDestroy?: boolean | undefined;
    emitClose?: boolean | undefined;
    signal?: NodeJS.AbortSignalLike | undefined;
  }

  export class ReadStream extends Readable {
    readonly path: string;
    readonly bytesRead: number;
    readonly pending: boolean;
  }

  export class WriteStream extends Writable {
    readonly path: string;
    readonly bytesWritten: number;
    readonly pending: boolean;
  }

  export const constants: {
    readonly F_OK: number;
    readonly R_OK: number;
    readonly W_OK: number;
    readonly X_OK: number;
    readonly COPYFILE_EXCL: number;
    readonly COPYFILE_FICLONE: number;
    readonly COPYFILE_FICLONE_FORCE: number;
    readonly O_RDONLY: number;
    readonly O_WRONLY: number;
    readonly O_RDWR: number;
    readonly O_CREAT: number;
    readonly O_EXCL: number;
    readonly O_TRUNC: number;
    readonly O_APPEND: number;
    readonly S_IFMT: number;
    readonly S_IFREG: number;
    readonly S_IFDIR: number;
    readonly S_IFLNK: number;
  };

  export function readFileSync(path: PathLike, options?: { encoding?: null | undefined; flag?: string | undefined } | null): Buffer;
  export function readFileSync(path: PathLike, options: { encoding: BufferEncoding; flag?: string | undefined } | BufferEncoding): string;
  export function readFileSync(path: PathLike, options?: { encoding?: BufferEncoding | null | undefined; flag?: string | undefined } | BufferEncoding | null): string | Buffer;

  export function writeFileSync(path: PathLike, data: string | ArrayBufferView, options?: WriteFileOptions | BufferEncoding | null): void;
  export function appendFileSync(path: PathLike, data: string | ArrayBufferView, options?: WriteFileOptions | BufferEncoding | null): void;
  export function mkdirSync(path: PathLike, options?: MakeDirectoryOptions | number | string | null): string | undefined;
  export function readdirSync(path: PathLike, options?: { encoding?: BufferEncoding | null | undefined; withFileTypes?: false | undefined; recursive?: boolean | undefined } | BufferEncoding | null): string[];
  export function readdirSync(path: PathLike, options: { encoding?: BufferEncoding | null | undefined; withFileTypes: true; recursive?: boolean | undefined }): Dirent[];
  export function statSync(path: PathLike, options?: { throwIfNoEntry?: true | undefined }): Stats;
  export function statSync(path: PathLike, options: { throwIfNoEntry: false }): Stats | undefined;
  export function statSync(path: PathLike, options?: StatSyncOptions): Stats | undefined;
  export function lstatSync(path: PathLike, options?: { throwIfNoEntry?: true | undefined }): Stats;
  export function lstatSync(path: PathLike, options: { throwIfNoEntry: false }): Stats | undefined;
  export function lstatSync(path: PathLike, options?: StatSyncOptions): Stats | undefined;
  export function existsSync(path: PathLike): boolean;
  export function accessSync(path: PathLike, mode?: number): void;
  export function unlinkSync(path: PathLike): void;
  export function rmSync(path: PathLike, options?: RmOptions): void;
  export function rmdirSync(path: PathLike, options?: { recursive?: boolean | undefined }): void;
  export function renameSync(oldPath: PathLike, newPath: PathLike): void;
  export interface CopySyncOptions {
    dereference?: boolean | undefined;
    errorOnExist?: boolean | undefined;
    filter?: ((source: string, destination: string) => boolean) | undefined;
    force?: boolean | undefined;
    preserveTimestamps?: boolean | undefined;
    recursive?: boolean | undefined;
    verbatimSymlinks?: boolean | undefined;
  }

  export function copyFileSync(src: PathLike, dest: PathLike, mode?: number): void;
  export function realpathSync(path: PathLike, options?: { encoding?: BufferEncoding | null | undefined } | BufferEncoding | null): string;
  export function mkdtempSync(prefix: string | Uint8Array, options?: { encoding?: BufferEncoding | null | undefined } | BufferEncoding | null): string;
  export function mkdtempSync(prefix: string | Uint8Array, options: { encoding: "buffer" } | "buffer"): Buffer;
  export function truncateSync(path: PathLike, len?: number | null): void;
  export function cpSync(source: PathLike, destination: PathLike, opts?: CopySyncOptions): void;
  export function openSync(path: PathLike, flags?: string | number, mode?: string | number | null): number;
  export function closeSync(fd: number): void;
  export function fstatSync(fd: number, options?: { bigint?: false | undefined }): Stats;
  export function ftruncateSync(fd: number, len?: number | null): void;
  export function fsyncSync(fd: number): void;
  export function fdatasyncSync(fd: number): void;
  export function readSync(
    fd: number,
    buffer: NodeJS.ArrayBufferView,
    offset?: number | { offset?: number | undefined; length?: number | undefined; position?: number | null | undefined },
    length?: number,
    position?: number | null,
  ): number;
  export function writeSync(
    fd: number,
    buffer: NodeJS.ArrayBufferView,
    offset?: number | null,
    length?: number | null,
    position?: number | null,
  ): number;
  export function writeSync(
    fd: number,
    string: string,
    position?: number | null,
    encoding?: BufferEncoding | null,
  ): number;

  export function readFile(path: PathLike, callback: (err: NodeJS.ErrnoException | null, data: Buffer) => void): void;
  export function readFile(path: PathLike, options: { encoding: BufferEncoding; flag?: string | undefined } | BufferEncoding, callback: (err: NodeJS.ErrnoException | null, data: string) => void): void;
  export function readFile(path: PathLike, options: { encoding?: BufferEncoding | null | undefined; flag?: string | undefined } | BufferEncoding | null | undefined, callback: (err: NodeJS.ErrnoException | null, data: string | Buffer) => void): void;
  export function writeFile(path: PathLike, data: string | ArrayBufferView, callback: NoParamCallback): void;
  export function writeFile(path: PathLike, data: string | ArrayBufferView, options: WriteFileOptions | BufferEncoding | null | undefined, callback: NoParamCallback): void;
  export function appendFile(path: PathLike, data: string | ArrayBufferView, callback: NoParamCallback): void;
  export function appendFile(path: PathLike, data: string | ArrayBufferView, options: WriteFileOptions | BufferEncoding | null | undefined, callback: NoParamCallback): void;
  export function mkdir(path: PathLike, callback: (err: NodeJS.ErrnoException | null, path?: string) => void): void;
  export function mkdir(path: PathLike, options: MakeDirectoryOptions | number | string | null | undefined, callback: (err: NodeJS.ErrnoException | null, path?: string) => void): void;
  export function readdir(path: PathLike, callback: (err: NodeJS.ErrnoException | null, files: string[]) => void): void;
  export function readdir(path: PathLike, options: { withFileTypes: true; recursive?: boolean | undefined }, callback: (err: NodeJS.ErrnoException | null, files: Dirent[]) => void): void;
  export function readdir(path: PathLike, options: { encoding?: BufferEncoding | null | undefined; withFileTypes?: boolean | undefined; recursive?: boolean | undefined } | BufferEncoding | null | undefined, callback: (err: NodeJS.ErrnoException | null, files: string[] | Dirent[]) => void): void;
  export function stat(path: PathLike, callback: (err: NodeJS.ErrnoException | null, stats: Stats) => void): void;
  export function lstat(path: PathLike, callback: (err: NodeJS.ErrnoException | null, stats: Stats) => void): void;
  export function exists(path: PathLike, callback: (exists: boolean) => void): void;
  export function access(path: PathLike, callback: NoParamCallback): void;
  export function access(path: PathLike, mode: number | undefined, callback: NoParamCallback): void;
  export function unlink(path: PathLike, callback: NoParamCallback): void;
  export function rm(path: PathLike, callback: NoParamCallback): void;
  export function rm(path: PathLike, options: RmOptions, callback: NoParamCallback): void;
  export function rmdir(path: PathLike, callback: NoParamCallback): void;
  export function rmdir(path: PathLike, options: { recursive?: boolean | undefined }, callback: NoParamCallback): void;
  export function rename(oldPath: PathLike, newPath: PathLike, callback: NoParamCallback): void;
  export function copyFile(src: PathLike, dest: PathLike, callback: NoParamCallback): void;
  export function copyFile(src: PathLike, dest: PathLike, mode: number, callback: NoParamCallback): void;
  export function realpath(path: PathLike, callback: (err: NodeJS.ErrnoException | null, resolvedPath: string) => void): void;
  export function realpath(path: PathLike, options: { encoding?: BufferEncoding | null | undefined } | BufferEncoding | null | undefined, callback: (err: NodeJS.ErrnoException | null, resolvedPath: string) => void): void;
  export function mkdtemp(prefix: string | Uint8Array, callback: (err: NodeJS.ErrnoException | null, folder: string) => void): void;
  export function mkdtemp(prefix: string | Uint8Array, options: { encoding?: BufferEncoding | null | undefined } | BufferEncoding | null | undefined, callback: (err: NodeJS.ErrnoException | null, folder: string) => void): void;
  export function truncate(path: PathLike, callback: NoParamCallback): void;
  export function truncate(path: PathLike, len: number | null | undefined, callback: NoParamCallback): void;
  export function cp(source: PathLike, destination: PathLike, callback: NoParamCallback): void;
  export function cp(source: PathLike, destination: PathLike, opts: CopySyncOptions, callback: NoParamCallback): void;
  export function open(path: PathLike, callback: (err: NodeJS.ErrnoException | null, fd: number) => void): void;
  export function open(path: PathLike, flags: string | number | undefined, callback: (err: NodeJS.ErrnoException | null, fd: number) => void): void;
  export function open(path: PathLike, flags: string | number | undefined, mode: string | number | null | undefined, callback: (err: NodeJS.ErrnoException | null, fd: number) => void): void;
  export function close(fd: number, callback?: NoParamCallback): void;
  export function fstat(fd: number, callback: (err: NodeJS.ErrnoException | null, stats: Stats) => void): void;
  export function ftruncate(fd: number, callback: NoParamCallback): void;
  export function ftruncate(fd: number, len: number | null | undefined, callback: NoParamCallback): void;
  export function fsync(fd: number, callback: NoParamCallback): void;
  export function fdatasync(fd: number, callback: NoParamCallback): void;
  export function read<TBuffer extends NodeJS.ArrayBufferView>(
    fd: number,
    buffer: TBuffer,
    offset: number,
    length: number,
    position: number | null,
    callback: (err: NodeJS.ErrnoException | null, bytesRead: number, buffer: TBuffer) => void,
  ): void;
  export function write<TBuffer extends NodeJS.ArrayBufferView>(
    fd: number,
    buffer: TBuffer,
    offset: number | null | undefined,
    length: number | null | undefined,
    position: number | null | undefined,
    callback: (err: NodeJS.ErrnoException | null, written: number, buffer: TBuffer) => void,
  ): void;
  export function write(
    fd: number,
    string: string,
    callback: (err: NodeJS.ErrnoException | null, written: number, str: string) => void,
  ): void;
  export class Dir implements AsyncIterable<Dirent> {
    readonly path: string;
    read(): Promise<Dirent | null>;
    read(cb: (err: NodeJS.ErrnoException | null, dirEnt: Dirent | null) => void): void;
    readSync(): Dirent | null;
    close(): Promise<void>;
    close(cb: NoParamCallback): void;
    closeSync(): void;
    [Symbol.asyncIterator](): AsyncIterableIterator<Dirent>;
  }
  export interface StatFsBase<T> {
    type: T;
    bsize: T;
    blocks: T;
    bfree: T;
    bavail: T;
    files: T;
    ffree: T;
  }
  export function opendirSync(path: PathLike, options?: Record<string, unknown>): Dir;
  export function opendir(path: PathLike, callback: (err: NodeJS.ErrnoException | null, dir: Dir) => void): void;
  export function opendir(path: PathLike, options: Record<string, unknown>, callback: (err: NodeJS.ErrnoException | null, dir: Dir) => void): void;
  export function readvSync(fd: number, buffers: readonly NodeJS.ArrayBufferView[], position?: number | null): number;
  export function readv(fd: number, buffers: readonly NodeJS.ArrayBufferView[], callback: (err: NodeJS.ErrnoException | null, bytesRead: number, buffers: readonly NodeJS.ArrayBufferView[]) => void): void;
  export function readv(fd: number, buffers: readonly NodeJS.ArrayBufferView[], position: number | null, callback: (err: NodeJS.ErrnoException | null, bytesRead: number, buffers: readonly NodeJS.ArrayBufferView[]) => void): void;
  export function writevSync(fd: number, buffers: readonly NodeJS.ArrayBufferView[], position?: number | null): number;
  export function writev(fd: number, buffers: readonly NodeJS.ArrayBufferView[], callback: (err: NodeJS.ErrnoException | null, bytesWritten: number, buffers: readonly NodeJS.ArrayBufferView[]) => void): void;
  export function writev(fd: number, buffers: readonly NodeJS.ArrayBufferView[], position: number | null, callback: (err: NodeJS.ErrnoException | null, bytesWritten: number, buffers: readonly NodeJS.ArrayBufferView[]) => void): void;
  export function openAsBlob(path: PathLike, options?: { type?: string | undefined }): Promise<unknown>;
  export function mkdtempDisposableSync(prefix: string, options?: Record<string, unknown>): { path: string; remove(): void };
  export function statfsSync(path: PathLike, options?: { bigint?: false | undefined }): StatFsBase<number>;
  export function statfsSync(path: PathLike, options: { bigint: true }): StatFsBase<bigint>;
  export function statfs(path: PathLike, callback: (err: NodeJS.ErrnoException | null, stats: StatFsBase<number>) => void): void;
  export function statfs(path: PathLike, options: Record<string, unknown>, callback: (err: NodeJS.ErrnoException | null, stats: StatFsBase<number> | StatFsBase<bigint>) => void): void;
  export function chmodSync(path: PathLike, mode: string | number): void;
  export function chmod(path: PathLike, mode: string | number, callback: NoParamCallback): void;
  export function chownSync(path: PathLike, uid: number, gid: number): void;
  export function chown(path: PathLike, uid: number, gid: number, callback: NoParamCallback): void;
  export function lchmodSync(path: PathLike, mode: string | number): void;
  export function lchmod(path: PathLike, mode: string | number, callback: NoParamCallback): void;
  export function lchownSync(path: PathLike, uid: number, gid: number): void;
  export function lchown(path: PathLike, uid: number, gid: number, callback: NoParamCallback): void;
  export function fchmodSync(fd: number, mode: string | number): void;
  export function fchmod(fd: number, mode: string | number, callback: NoParamCallback): void;
  export function fchownSync(fd: number, uid: number, gid: number): void;
  export function fchown(fd: number, uid: number, gid: number, callback: NoParamCallback): void;
  export function utimesSync(path: PathLike, atime: string | number | Date, mtime: string | number | Date): void;
  export function utimes(path: PathLike, atime: string | number | Date, mtime: string | number | Date, callback: NoParamCallback): void;
  export function lutimesSync(path: PathLike, atime: string | number | Date, mtime: string | number | Date): void;
  export function lutimes(path: PathLike, atime: string | number | Date, mtime: string | number | Date, callback: NoParamCallback): void;
  export function futimesSync(fd: number, atime: string | number | Date, mtime: string | number | Date): void;
  export function futimes(fd: number, atime: string | number | Date, mtime: string | number | Date, callback: NoParamCallback): void;
  export function linkSync(existingPath: PathLike, newPath: PathLike): void;
  export function link(existingPath: PathLike, newPath: PathLike, callback: NoParamCallback): void;
  export function symlinkSync(target: PathLike, path: PathLike, type?: string | null): void;
  export function symlink(target: PathLike, path: PathLike, callback: NoParamCallback): void;
  export function symlink(target: PathLike, path: PathLike, type: string | null | undefined, callback: NoParamCallback): void;
  export function readlinkSync(path: PathLike, options?: Record<string, unknown> | BufferEncoding | null): string | Buffer;
  export function readlink(path: PathLike, callback: (err: NodeJS.ErrnoException | null, linkString: string) => void): void;
  export function readlink(path: PathLike, options: Record<string, unknown> | BufferEncoding | null, callback: (err: NodeJS.ErrnoException | null, linkString: string | Buffer) => void): void;
  export function watch(filename: PathLike, optionsOrListener?: unknown, listener?: unknown): unknown;
  export function watchFile(filename: PathLike, optionsOrListener: unknown, listener?: unknown): unknown;
  export function unwatchFile(filename: PathLike, listener?: unknown): void;
  export function globSync(pattern: string | readonly string[], options?: Record<string, unknown>): string[];
  export function glob(pattern: string | readonly string[], callback: (err: NodeJS.ErrnoException | null, matches: string[]) => void): void;
  export function glob(pattern: string | readonly string[], options: Record<string, unknown>, callback: (err: NodeJS.ErrnoException | null, matches: string[]) => void): void;
  export const FileReadStream: typeof ReadStream;
  export const FileWriteStream: typeof WriteStream;
  export function createReadStream(path: PathLike, options?: BufferEncoding | ReadStreamOptions): ReadStream;
  export function createWriteStream(path: PathLike, options?: BufferEncoding | WriteStreamOptions): WriteStream;

  export const promises: typeof import("node:fs/promises");

  const fs: Omit<typeof import("node:fs"), "default">;
  export default fs;
}

declare module "fs" {
  export * from "node:fs";
  export { default } from "node:fs";
}

declare module "node:fs/promises" {
  import { CopySyncOptions, Dir, Dirent, MakeDirectoryOptions, PathLike, RmOptions, StatFsBase, Stats, WriteFileOptions, constants as fsConstants } from "node:fs";

  export interface FileHandle {
    readonly fd: number;
    stat(options?: { bigint?: false | undefined }): Promise<Stats>;
    read<T extends NodeJS.ArrayBufferView = Buffer>(
      buffer?: T,
      offset?: number | null,
      length?: number | null,
      position?: number | null,
    ): Promise<{ bytesRead: number; buffer: T }>;
    write<T extends NodeJS.ArrayBufferView>(
      data: T,
      offset?: number | null,
      length?: number | null,
      position?: number | null,
    ): Promise<{ bytesWritten: number; buffer: T }>;
    write(data: string, position?: number | null, encoding?: BufferEncoding | null): Promise<{ bytesWritten: number; buffer: string }>;
    readFile(options?: { encoding?: BufferEncoding | null | undefined; flag?: string | undefined } | BufferEncoding | null): Promise<string | Buffer>;
    writeFile(data: string | ArrayBufferView, options?: WriteFileOptions | BufferEncoding | null): Promise<void>;
    truncate(len?: number): Promise<void>;
    sync(): Promise<void>;
    datasync(): Promise<void>;
    close(): Promise<void>;
  }

  export const constants: typeof fsConstants;
  export function open(path: PathLike, flags?: string | number, mode?: string | number): Promise<FileHandle>;
  export function readFile(path: PathLike, options?: { encoding?: null | undefined; flag?: string | undefined } | null): Promise<Buffer>;
  export function readFile(path: PathLike, options: { encoding: BufferEncoding; flag?: string | undefined } | BufferEncoding): Promise<string>;
  export function readFile(path: PathLike, options?: { encoding?: BufferEncoding | null | undefined; flag?: string | undefined } | BufferEncoding | null): Promise<string | Buffer>;
  export function writeFile(path: PathLike, data: string | ArrayBufferView, options?: WriteFileOptions | BufferEncoding | null): Promise<void>;
  export function appendFile(path: PathLike, data: string | ArrayBufferView, options?: WriteFileOptions | BufferEncoding | null): Promise<void>;
  export function mkdir(path: PathLike, options?: MakeDirectoryOptions | number | string | null): Promise<string | undefined>;
  export function readdir(path: PathLike, options?: { encoding?: BufferEncoding | null | undefined; withFileTypes?: false | undefined; recursive?: boolean | undefined } | BufferEncoding | null): Promise<string[]>;
  export function readdir(path: PathLike, options: { encoding?: BufferEncoding | null | undefined; withFileTypes: true; recursive?: boolean | undefined }): Promise<Dirent[]>;
  export function stat(path: PathLike): Promise<Stats>;
  export function lstat(path: PathLike): Promise<Stats>;
  export function access(path: PathLike, mode?: number): Promise<void>;
  export function unlink(path: PathLike): Promise<void>;
  export function rm(path: PathLike, options?: RmOptions): Promise<void>;
  export function rmdir(path: PathLike, options?: { recursive?: boolean | undefined }): Promise<void>;
  export function rename(oldPath: PathLike, newPath: PathLike): Promise<void>;
  export function copyFile(src: PathLike, dest: PathLike, mode?: number): Promise<void>;
  export function realpath(path: PathLike, options?: { encoding?: BufferEncoding | null | undefined } | BufferEncoding | null): Promise<string>;
  export function mkdtemp(prefix: string | Uint8Array, options?: { encoding?: BufferEncoding | null | undefined } | BufferEncoding | null): Promise<string>;
  export function mkdtemp(prefix: string | Uint8Array, options: { encoding: "buffer" } | "buffer"): Promise<Buffer>;
  export function truncate(path: PathLike, len?: number | null): Promise<void>;
  export function cp(source: PathLike, destination: PathLike, opts?: CopySyncOptions): Promise<void>;
  export function opendir(path: PathLike, options?: Record<string, unknown>): Promise<Dir>;
  export function statfs(path: PathLike, options?: { bigint?: false | undefined }): Promise<StatFsBase<number>>;
  export function statfs(path: PathLike, options: { bigint: true }): Promise<StatFsBase<bigint>>;
  export function mkdtempDisposable(prefix: string, options?: Record<string, unknown>): Promise<{ path: string; remove(): Promise<void> }>;
  export function chmod(path: PathLike, mode: string | number): Promise<void>;
  export function chown(path: PathLike, uid: number, gid: number): Promise<void>;
  export function lchmod(path: PathLike, mode: string | number): Promise<void>;
  export function lchown(path: PathLike, uid: number, gid: number): Promise<void>;
  export function utimes(path: PathLike, atime: string | number | Date, mtime: string | number | Date): Promise<void>;
  export function lutimes(path: PathLike, atime: string | number | Date, mtime: string | number | Date): Promise<void>;
  export function link(existingPath: PathLike, newPath: PathLike): Promise<void>;
  export function symlink(target: PathLike, path: PathLike, type?: string | null): Promise<void>;
  export function readlink(path: PathLike, options?: Record<string, unknown> | BufferEncoding | null): Promise<string | Buffer>;
  export function watch(filename: PathLike, options?: Record<string, unknown>): AsyncIterable<{ eventType: string; filename: string | null }>;
  export function glob(pattern: string | readonly string[], options?: Record<string, unknown>): AsyncIterable<string>;

  const fsPromises: Omit<typeof import("node:fs/promises"), "default">;
  export default fsPromises;
}

declare module "fs/promises" {
  export * from "node:fs/promises";
  export { default } from "node:fs/promises";
}


// ============================================================================
// Additional Built-ins: node:os, node:perf_hooks, node:constants, node:module
// ============================================================================

declare module "node:os" {
  export interface CpuInfo {
    model: string;
    speed: number;
    times: { user: number; nice: number; sys: number; idle: number; irq: number };
  }
  export interface UserInfo<T> {
    username: T;
    uid: number;
    gid: number;
    shell: T | null;
    homedir: T;
  }
  export const EOL: string;
  export const devNull: string;
  export function arch(): string;
  export function platform(): string;
  export function type(): string;
  export function release(): string;
  export function version(): string;
  export function machine(): string;
  export function endianness(): "BE" | "LE";
  export function hostname(): string;
  export function homedir(): string;
  export function tmpdir(): string;
  export function uptime(): number;
  export function loadavg(): number[];
  export function totalmem(): number;
  export function freemem(): number;
  export function availableParallelism(): number;
  export function cpus(): CpuInfo[];
  export function networkInterfaces(): Record<string, unknown[] | undefined>;
  export function userInfo(options?: { encoding?: "utf8" | undefined }): UserInfo<string>;
  export function userInfo(options: { encoding: "buffer" }): UserInfo<Buffer>;
  export function getPriority(pid?: number): number;
  export function setPriority(priority: number): void;
  export function setPriority(pid: number, priority: number): void;
  export const constants: {
    readonly UV_UDP_REUSEADDR: number;
    readonly errno: Record<string, number>;
    readonly signals: Record<string, number>;
    readonly priority: Record<string, number>;
  };

  const os: Omit<typeof import("node:os"), "default">;
  export default os;
}

declare module "os" {
  export * from "node:os";
  export { default } from "node:os";
}

declare module "node:perf_hooks" {
  export interface PerformanceLike {
    now(): number;
    readonly timeOrigin: number;
    mark(name: string, options?: { detail?: unknown; startTime?: number | undefined }): PerformanceMark;
    measure(
      name: string,
      startOrMeasureOptions?: string | { detail?: unknown; start?: string | number | undefined; end?: string | number | undefined; duration?: number | undefined },
      endMark?: string,
    ): PerformanceMeasure;
    clearMarks(name?: string): void;
    clearMeasures(name?: string): void;
    getEntries(): PerformanceEntry[];
    getEntriesByName(name: string, type?: string): PerformanceEntry[];
    getEntriesByType(type: string): PerformanceEntry[];
    timerify<T extends (...args: any[]) => any>(fn: T): T;
    eventLoopUtilization(u1?: { idle: number; active: number; utilization: number }, u2?: { idle: number; active: number; utilization: number }): { idle: number; active: number; utilization: number };
    toJSON(): { timeOrigin: number };
  }
  export const performance: PerformanceLike;
  export class PerformanceEntry {
    readonly name: string;
    readonly entryType: string;
    readonly startTime: number;
    readonly duration: number;
    toJSON(): Record<string, unknown>;
  }
  export class PerformanceMark extends PerformanceEntry {
    readonly detail: unknown;
  }
  export class PerformanceMeasure extends PerformanceEntry {
    readonly detail: unknown;
  }
  export class PerformanceObserverEntryList {
    getEntries(): PerformanceEntry[];
    getEntriesByName(name: string, type?: string): PerformanceEntry[];
    getEntriesByType(type: string): PerformanceEntry[];
  }
  export class PerformanceObserver {
    constructor(callback: (list: PerformanceObserverEntryList, observer: PerformanceObserver) => void);
    observe(options: { entryTypes?: string[] | undefined; type?: string | undefined; buffered?: boolean | undefined }): void;
    disconnect(): void;
    takeRecords(): PerformanceEntry[];
    static readonly supportedEntryTypes: readonly string[];
  }
  export const constants: Record<string, number>;
  export function monitorEventLoopDelay(options?: { resolution?: number | undefined }): Record<string, unknown>;
  export const timerify: PerformanceLike["timerify"];
  export const eventLoopUtilization: PerformanceLike["eventLoopUtilization"];

  const perfHooks: Omit<typeof import("node:perf_hooks"), "default">;
  export default perfHooks;
}

declare module "perf_hooks" {
  export * from "node:perf_hooks";
  export { default } from "node:perf_hooks";
}

declare module "node:constants" {
  export const E2BIG: number;
  export const EACCES: number;
  export const EADDRINUSE: number;
  export const EADDRNOTAVAIL: number;
  export const EAFNOSUPPORT: number;
  export const EAGAIN: number;
  export const EALREADY: number;
  export const EBADF: number;
  export const EBADMSG: number;
  export const EBUSY: number;
  export const ECANCELED: number;
  export const ECHILD: number;
  export const ECONNABORTED: number;
  export const ECONNREFUSED: number;
  export const ECONNRESET: number;
  export const EDEADLK: number;
  export const EDESTADDRREQ: number;
  export const EDOM: number;
  export const EDQUOT: number;
  export const EEXIST: number;
  export const EFAULT: number;
  export const EFBIG: number;
  export const EHOSTUNREACH: number;
  export const EIDRM: number;
  export const EILSEQ: number;
  export const EINPROGRESS: number;
  export const EINTR: number;
  export const EINVAL: number;
  export const EIO: number;
  export const EISCONN: number;
  export const EISDIR: number;
  export const ELOOP: number;
  export const EMFILE: number;
  export const EMLINK: number;
  export const EMSGSIZE: number;
  export const EMULTIHOP: number;
  export const ENAMETOOLONG: number;
  export const ENETDOWN: number;
  export const ENETRESET: number;
  export const ENETUNREACH: number;
  export const ENFILE: number;
  export const ENOBUFS: number;
  export const ENODATA: number;
  export const ENODEV: number;
  export const ENOENT: number;
  export const ENOEXEC: number;
  export const ENOLCK: number;
  export const ENOLINK: number;
  export const ENOMEM: number;
  export const ENOMSG: number;
  export const ENOPROTOOPT: number;
  export const ENOSPC: number;
  export const ENOSR: number;
  export const ENOSTR: number;
  export const ENOSYS: number;
  export const ENOTCONN: number;
  export const ENOTDIR: number;
  export const ENOTEMPTY: number;
  export const ENOTSOCK: number;
  export const ENOTSUP: number;
  export const ENOTTY: number;
  export const ENXIO: number;
  export const EOPNOTSUPP: number;
  export const EOVERFLOW: number;
  export const EPERM: number;
  export const EPIPE: number;
  export const EPROTO: number;
  export const EPROTONOSUPPORT: number;
  export const EPROTOTYPE: number;
  export const ERANGE: number;
  export const EROFS: number;
  export const ESPIPE: number;
  export const ESRCH: number;
  export const ESTALE: number;
  export const ETIME: number;
  export const ETIMEDOUT: number;
  export const ETXTBSY: number;
  export const EWOULDBLOCK: number;
  export const EXDEV: number;
  export const SIGHUP: number;
  export const SIGINT: number;
  export const SIGQUIT: number;
  export const SIGILL: number;
  export const SIGTRAP: number;
  export const SIGABRT: number;
  export const SIGBUS: number;
  export const SIGFPE: number;
  export const SIGKILL: number;
  export const SIGUSR1: number;
  export const SIGSEGV: number;
  export const SIGUSR2: number;
  export const SIGPIPE: number;
  export const SIGALRM: number;
  export const SIGTERM: number;
  export const SIGCHLD: number;
  export const SIGCONT: number;
  export const SIGSTOP: number;
  export const SIGTSTP: number;
  export const SIGTTIN: number;
  export const SIGTTOU: number;
  export const SIGURG: number;
  export const SIGXCPU: number;
  export const SIGXFSZ: number;
  export const SIGVTALRM: number;
  export const SIGPROF: number;
  export const SIGWINCH: number;
  export const SIGIO: number;
  export const SIGSYS: number;
  export const F_OK: number;
  export const R_OK: number;
  export const W_OK: number;
  export const X_OK: number;
  export const COPYFILE_EXCL: number;
  export const COPYFILE_FICLONE: number;
  export const COPYFILE_FICLONE_FORCE: number;
  export const O_RDONLY: number;
  export const O_WRONLY: number;
  export const O_RDWR: number;
  export const O_CREAT: number;
  export const O_EXCL: number;
  export const O_NOCTTY: number;
  export const O_TRUNC: number;
  export const O_APPEND: number;
  export const O_DIRECTORY: number;
  export const O_NOATIME: number;
  export const O_NOFOLLOW: number;
  export const O_SYNC: number;
  export const O_DSYNC: number;
  export const O_NONBLOCK: number;
  export const S_IFMT: number;
  export const S_IFREG: number;
  export const S_IFDIR: number;
  export const S_IFCHR: number;
  export const S_IFBLK: number;
  export const S_IFIFO: number;
  export const S_IFLNK: number;
  export const S_IFSOCK: number;
  export const S_IRWXU: number;
  export const S_IRUSR: number;
  export const S_IWUSR: number;
  export const S_IXUSR: number;
  export const S_IRWXG: number;
  export const S_IRGRP: number;
  export const S_IWGRP: number;
  export const S_IXGRP: number;
  export const S_IRWXO: number;
  export const S_IROTH: number;
  export const S_IWOTH: number;
  export const S_IXOTH: number;
  export const OPENSSL_VERSION_NUMBER: number;
  export const RSA_PKCS1_PADDING: number;
  export const RSA_NO_PADDING: number;
  export const RSA_PKCS1_OAEP_PADDING: number;
  export const RSA_X931_PADDING: number;
  export const RSA_PKCS1_PSS_PADDING: number;
  export const RSA_PSS_SALTLEN_DIGEST: number;
  export const RSA_PSS_SALTLEN_MAX_SIGN: number;
  export const RSA_PSS_SALTLEN_AUTO: number;
  export const TLS1_VERSION: number;
  export const TLS1_1_VERSION: number;
  export const TLS1_2_VERSION: number;
  export const TLS1_3_VERSION: number;
  export const POINT_CONVERSION_COMPRESSED: number;
  export const POINT_CONVERSION_UNCOMPRESSED: number;
  export const POINT_CONVERSION_HYBRID: number;
  export const UV_DIRENT_UNKNOWN: number;
  export const UV_DIRENT_FILE: number;
  export const UV_DIRENT_DIR: number;
  export const UV_DIRENT_LINK: number;
  export const UV_DIRENT_FIFO: number;
  export const UV_DIRENT_SOCKET: number;
  export const UV_DIRENT_CHAR: number;
  export const UV_DIRENT_BLOCK: number;
  export const UV_FS_COPYFILE_EXCL: number;
  export const UV_FS_COPYFILE_FICLONE: number;
  export const UV_FS_COPYFILE_FICLONE_FORCE: number;
  export const UV_FS_SYMLINK_DIR: number;
  export const UV_FS_SYMLINK_JUNCTION: number;
  export const PRIORITY_LOW: number;
  export const PRIORITY_BELOW_NORMAL: number;
  export const PRIORITY_NORMAL: number;
  export const PRIORITY_ABOVE_NORMAL: number;
  export const PRIORITY_HIGH: number;
  export const PRIORITY_HIGHEST: number;
  export const RSA_SSLV23_PADDING: number;
  export const O_DIRECT: number;
  export const SIGIOT: number;
  export const SIGPOLL: number;
  export const SIGPWR: number;
  export const SIGSTKFLT: number;
  export const defaultCoreCipherList: string;
  const constants: Omit<typeof import("node:constants"), "default">;
  export default constants;
}

declare module "constants" {
  export * from "node:constants";
  export { default } from "node:constants";
}

declare module "node:module" {
  import { URL } from "node:url";

  export interface NodeRequire {
    (id: string): unknown;
    resolve: {
      (id: string): string;
      paths(request: string): string[] | null;
    };
    cache: Record<string, unknown>;
    extensions: Record<string, unknown>;
    main: unknown;
  }

  export const builtinModules: readonly string[];
  export const globalPaths: string[];
  export const constants: {
    readonly compileCacheStatus: {
      readonly FAILED: number;
      readonly ENABLED: number;
      readonly ALREADY_ENABLED: number;
      readonly DISABLED: number;
    };
  };
  export class SourceMap {
    readonly payload: unknown;
    constructor(payload: unknown, lineLengths?: readonly number[]);
    findEntry(lineOffset: number, columnOffset: number): Record<string, unknown>;
    findOrigin(lineNumber: number, columnNumber: number): Record<string, unknown>;
  }
  export function findSourceMap(path: string): SourceMap | undefined;
  export function getSourceMapsSupport(): { enabled: boolean; nodeModules: boolean; generatedCode: boolean };
  export function setSourceMapsSupport(enabled: boolean, options?: { nodeModules?: boolean; generatedCode?: boolean }): void;
  export function enableCompileCache(cacheDir?: string): { status: number; message?: string; directory?: string };
  export function flushCompileCache(): void;
  export function getCompileCacheDir(): string | undefined;
  export function findPackageJSON(specifier: string | URL, base?: string | URL): string | undefined;
  export function register(specifier: string | URL, parentURL?: string | URL, options?: Record<string, unknown>): void;
  export function registerHooks(hooks: Record<string, unknown>): { deregister(): void };
  export function runMain(): void;
  export function stripTypeScriptTypes(code: string, options?: Record<string, unknown>): string;
  export function isBuiltin(moduleName: string): boolean;
  export function createRequire(filename: string | URL): NodeRequire;
  export function syncBuiltinESMExports(): void;
  export class Module {
    id: string;
    path: string;
    exports: unknown;
    parent: Module | null;
    filename: string | null;
    loaded: boolean;
    children: Module[];
    constructor(id?: string, parent?: Module | null);
    static readonly builtinModules: readonly string[];
    static readonly globalPaths: string[];
    static readonly constants: typeof constants;
    static SourceMap: typeof SourceMap;
    static findSourceMap: typeof findSourceMap;
    static getSourceMapsSupport: typeof getSourceMapsSupport;
    static setSourceMapsSupport: typeof setSourceMapsSupport;
    static enableCompileCache: typeof enableCompileCache;
    static flushCompileCache: typeof flushCompileCache;
    static getCompileCacheDir: typeof getCompileCacheDir;
    static findPackageJSON: typeof findPackageJSON;
    static register: typeof register;
    static registerHooks: typeof registerHooks;
    static runMain: typeof runMain;
    static stripTypeScriptTypes: typeof stripTypeScriptTypes;
    static isBuiltin: typeof isBuiltin;
    static createRequire: typeof createRequire;
    static syncBuiltinESMExports: typeof syncBuiltinESMExports;
  }

  export default Module;
}

declare module "module" {
  export * from "node:module";
  export { default } from "node:module";
}

declare module "node:tty" {
  import { Socket } from "node:net";

  export function isatty(fd: number): boolean;

  export class ReadStream extends Socket {
    constructor(fd: number, options?: Record<string, unknown>);
    fd: number;
    isTTY: boolean;
    isRaw: boolean;
    setRawMode(mode: boolean): this;
  }

  export class WriteStream extends Socket {
    constructor(fd: number);
    fd: number;
    isTTY: boolean;
    columns: number;
    rows: number;
    getColorDepth(env?: Record<string, string | undefined>): number;
    hasColors(count?: number, env?: Record<string, string | undefined>): boolean;
    getWindowSize(): [number, number];
    clearLine(dir: -1 | 0 | 1, callback?: () => void): boolean;
    clearScreenDown(callback?: () => void): boolean;
    cursorTo(x: number, y?: number | (() => void), callback?: () => void): boolean;
    moveCursor(dx: number, dy: number, callback?: () => void): boolean;
  }

  const tty: Omit<typeof import("node:tty"), "default">;
  export default tty;
}

declare module "tty" {
  export * from "node:tty";
  export { default } from "node:tty";
}

declare module "node:console" {
  export interface ConsoleConstructorOptions {
    stdout: NodeJS.WritableStream;
    stderr?: NodeJS.WritableStream | undefined;
    ignoreErrors?: boolean | undefined;
    colorMode?: boolean | "auto" | undefined;
    inspectOptions?: Record<string, unknown> | undefined;
    groupIndentation?: number | undefined;
  }

  export class Console {
    constructor(stdout: NodeJS.WritableStream, stderr?: NodeJS.WritableStream, ignoreErrors?: boolean);
    constructor(options: ConsoleConstructorOptions);
    log(...data: unknown[]): void;
    info(...data: unknown[]): void;
    debug(...data: unknown[]): void;
    warn(...data: unknown[]): void;
    error(...data: unknown[]): void;
    dir(item?: unknown, options?: Record<string, unknown>): void;
    dirxml(...data: unknown[]): void;
    trace(...data: unknown[]): void;
    assert(condition?: unknown, ...data: unknown[]): void;
    clear(): void;
    count(label?: string): void;
    countReset(label?: string): void;
    group(...label: unknown[]): void;
    groupCollapsed(...label: unknown[]): void;
    groupEnd(): void;
    time(label?: string): void;
    timeLog(label?: string, ...data: unknown[]): void;
    timeEnd(label?: string): void;
    table(tabularData: unknown, properties?: readonly string[]): void;
  }

  export function log(...data: unknown[]): void;
  export function info(...data: unknown[]): void;
  export function debug(...data: unknown[]): void;
  export function warn(...data: unknown[]): void;
  export function error(...data: unknown[]): void;
  export function dir(item?: unknown, options?: Record<string, unknown>): void;
  export function dirxml(...data: unknown[]): void;
  export function trace(...data: unknown[]): void;
  export function assert(condition?: unknown, ...data: unknown[]): void;
  export function clear(): void;
  export function count(label?: string): void;
  export function countReset(label?: string): void;
  export function group(...label: unknown[]): void;
  export function groupCollapsed(...label: unknown[]): void;
  export function groupEnd(): void;
  export function time(label?: string): void;
  export function timeLog(label?: string, ...data: unknown[]): void;
  export function timeEnd(label?: string): void;
  export function table(tabularData: unknown, properties?: readonly string[]): void;

  const consoleModule: Omit<typeof import("node:console"), "default">;
  export default consoleModule;
}

declare module "console" {
  export * from "node:console";
  export { default } from "node:console";
}

declare module "node:worker_threads" {
  import { EventEmitter } from "node:events";
  import { URL } from "node:url";

  export interface MessagePortLike {
    postMessage(value: unknown, transferList?: readonly unknown[]): void;
    start(): void;
    close(): void;
    onmessage: ((event: { data: unknown }) => void) | null;
    onmessageerror: ((event: { data: unknown }) => void) | null;
    addEventListener(type: string, listener: (event: { data: unknown }) => void): void;
    removeEventListener(type: string, listener: (event: { data: unknown }) => void): void;
    ref?(): this;
    unref?(): this;
  }

  export class MessagePort implements MessagePortLike {
    postMessage(value: unknown, transferList?: readonly unknown[]): void;
    start(): void;
    close(): void;
    onmessage: ((event: { data: unknown }) => void) | null;
    onmessageerror: ((event: { data: unknown }) => void) | null;
    addEventListener(type: string, listener: (event: { data: unknown }) => void): void;
    removeEventListener(type: string, listener: (event: { data: unknown }) => void): void;
  }

  export class MessageChannel {
    readonly port1: MessagePort;
    readonly port2: MessagePort;
  }

  export const isMainThread: boolean;
  export const threadId: number;
  export const parentPort: MessagePort | null;
  export const workerData: unknown;
  export const resourceLimits: Record<string, number | undefined>;
  export const SHARE_ENV: unique symbol;

  export class BroadcastChannel {
    readonly name: string;
    onmessage: ((event: { data: unknown }) => void) | null;
    onmessageerror: ((event: { data: unknown }) => void) | null;
    constructor(name: string);
    postMessage(message: unknown): void;
    close(): void;
    addEventListener(type: string, listener: (event: { data: unknown }) => void): void;
    removeEventListener(type: string, listener: (event: { data: unknown }) => void): void;
    ref(): this;
    unref(): this;
  }

  export class Worker extends EventEmitter {
    constructor(filename: string | URL, options?: Record<string, unknown>);
  }

  export function getEnvironmentData(key: unknown): unknown;
  export function setEnvironmentData(key: unknown, value?: unknown): void;
  export function markAsUntransferable(object: object): void;
  export function isMarkedAsUntransferable(object: object): boolean;
  export function markAsUncloneable(object: object): void;
  export function moveMessagePortToContext(port: MessagePort, contextifiedSandbox: object): MessagePort;
  export function receiveMessageOnPort(port: MessagePort): { message: unknown } | undefined;

  const workerThreads: Omit<typeof import("node:worker_threads"), "default">;
  export default workerThreads;
}

declare module "worker_threads" {
  export * from "node:worker_threads";
  export { default } from "node:worker_threads";
}

declare module "node:v8" {
  export interface HeapInfo {
    total_heap_size: number;
    total_heap_size_executable: number;
    total_physical_size: number;
    total_available_size: number;
    used_heap_size: number;
    heap_size_limit: number;
    malloced_memory: number;
    peak_malloced_memory: number;
    does_zap_garbage: number;
    number_of_native_contexts: number;
    number_of_detached_contexts: number;
    total_global_handles_size: number;
    used_global_handles_size: number;
    external_memory: number;
  }

  export interface HeapCodeStatistics {
    code_and_metadata_size: number;
    bytecode_and_metadata_size: number;
    external_script_source_size: number;
    cpu_profiler_metadata_size: number;
  }

  export function cachedDataVersionTag(): number;
  export function getHeapStatistics(): HeapInfo;
  export function getHeapSpaceStatistics(): Record<string, unknown>[];
  export function getHeapCodeStatistics(): HeapCodeStatistics;
  export function setFlagsFromString(flags: string): void;
  export function takeCoverage(): void;
  export function stopCoverage(): void;

  export const startupSnapshot: {
    readonly addSerializeCallback: (callback: (data: unknown) => void, data?: unknown) => void;
    readonly addDeserializeCallback: (callback: (data: unknown) => void, data?: unknown) => void;
    readonly setDeserializeMainFunction: (callback: (data: unknown) => void, data?: unknown) => void;
    readonly isBuildingSnapshot: () => boolean;
  };

  export class Serializer {
    writeHeader(): void;
    writeValue(value: unknown): void;
    releaseBuffer(): Buffer;
    writeUint32(value: number): void;
    writeDouble(value: number): void;
    writeRawBytes(buffer: NodeJS.ArrayBufferView): void;
  }

  export class Deserializer {
    constructor(buffer: NodeJS.ArrayBufferView);
    readHeader(): boolean;
    readValue(): unknown;
    readUint32(): number;
    readDouble(): number;
    readRawBytes(length: number): Buffer;
  }

  export class DefaultSerializer extends Serializer {}
  export class DefaultDeserializer extends Deserializer {}

  export function serialize(value: unknown): Buffer;
  export function deserialize(buffer: NodeJS.ArrayBufferView): unknown;

  const v8: Omit<typeof import("node:v8"), "default">;
  export default v8;
}

declare module "v8" {
  export * from "node:v8";
  export { default } from "node:v8";
}

declare module "node:punycode" {
  export const version: string;
  export const ucs2: {
    decode(string: string): number[];
    encode(codePoints: readonly number[]): string;
  };
  export function decode(string: string): string;
  export function encode(string: string): string;
  export function toASCII(domain: string): string;
  export function toUnicode(domain: string): string;

  const punycode: Omit<typeof import("node:punycode"), "default">;
  export default punycode;
}

declare module "punycode" {
  export * from "node:punycode";
  export { default } from "node:punycode";
}

declare module "node:child_process" {
  import { EventEmitter } from "node:events";

  export class ChildProcess extends EventEmitter {
    readonly pid?: number | undefined;
    readonly exitCode: number | null;
    readonly killed: boolean;
    kill(signal?: string | number): boolean;
  }

  export function spawn(command: string, args?: readonly string[], options?: Record<string, unknown>): ChildProcess;
  export function spawnSync(command: string, args?: readonly string[], options?: Record<string, unknown>): Record<string, unknown>;
  export function exec(command: string, options?: Record<string, unknown> | ((err: Error | null, stdout: string, stderr: string) => void), callback?: (err: Error | null, stdout: string, stderr: string) => void): ChildProcess;
  export function execSync(command: string, options?: Record<string, unknown>): Buffer | string;
  export function execFile(file: string, args?: readonly string[] | Record<string, unknown> | ((err: Error | null, stdout: string, stderr: string) => void), options?: Record<string, unknown> | ((err: Error | null, stdout: string, stderr: string) => void), callback?: (err: Error | null, stdout: string, stderr: string) => void): ChildProcess;
  export function execFileSync(file: string, args?: readonly string[], options?: Record<string, unknown>): Buffer | string;
  export function fork(modulePath: string, args?: readonly string[], options?: Record<string, unknown>): ChildProcess;

  const childProcess: Omit<typeof import("node:child_process"), "default">;
  export default childProcess;
}

declare module "child_process" {
  export * from "node:child_process";
  export { default } from "node:child_process";
}

declare module "node:http2" {
  import { EventEmitter } from "node:events";
  import { IncomingMessage, Server, ServerResponse } from "node:http";
  import { URL } from "node:url";

  export const sensitiveHeaders: unique symbol;
  export const constants: Readonly<Record<string, number | string>>;

  export interface Settings {
    headerTableSize?: number | undefined;
    enablePush?: boolean | undefined;
    initialWindowSize?: number | undefined;
    maxFrameSize?: number | undefined;
    maxConcurrentStreams?: number | undefined;
    maxHeaderSize?: number | undefined;
    maxHeaderListSize?: number | undefined;
    enableConnectProtocol?: boolean | undefined;
  }

  export function getDefaultSettings(): Settings;
  export function getPackedSettings(settings?: Settings): Buffer;
  export function getUnpackedSettings(buf: NodeJS.ArrayBufferView): Settings;

  export class Http2ServerRequest extends IncomingMessage {}
  export class Http2ServerResponse extends ServerResponse {}

  export interface ClientHttp2Session extends EventEmitter {
    readonly closed: boolean;
    readonly destroyed: boolean;
    close(callback?: () => void): void;
    destroy(error?: Error, code?: number): void;
    setTimeout(msecs: number, callback?: () => void): this;
    ref(): this;
    unref(): this;
    request(headers?: Record<string, unknown>, options?: Record<string, unknown>): unknown;
  }

  export function createServer(onRequestHandler?: (req: IncomingMessage, res: ServerResponse) => void): Server;
  export function createServer(options: Record<string, unknown>, onRequestHandler?: (req: IncomingMessage, res: ServerResponse) => void): Server;
  export function createSecureServer(onRequestHandler?: (req: IncomingMessage, res: ServerResponse) => void): Server;
  export function createSecureServer(options: Record<string, unknown>, onRequestHandler?: (req: IncomingMessage, res: ServerResponse) => void): Server;
  export function connect(authority: string | URL, options?: Record<string, unknown>, listener?: (session: ClientHttp2Session) => void): ClientHttp2Session;
  export function performServerHandshake(socket: unknown, options?: Record<string, unknown>): unknown;

  const http2: Omit<typeof import("node:http2"), "default">;
  export default http2;
}

declare module "http2" {
  export * from "node:http2";
  export { default } from "node:http2";
}

declare module "node:readline" {
  import { EventEmitter } from "node:events";

  export interface ReadLineOptions {
    input: NodeJS.ReadableStream;
    output?: NodeJS.WritableStream | undefined;
    completer?: ((line: string) => [string[], string]) | undefined;
    terminal?: boolean | undefined;
    prompt?: string | undefined;
    crlfDelay?: number | undefined;
    signal?: NodeJS.AbortSignalLike | undefined;
  }

  export class Interface extends EventEmitter {
    readonly line: string;
    readonly cursor: number;
    readonly terminal: boolean;
    readonly closed: boolean;
    setPrompt(prompt: string): void;
    getPrompt(): string;
    prompt(preserveCursor?: boolean): void;
    question(query: string, callback: (answer: string) => void): void;
    question(query: string, options: { signal?: NodeJS.AbortSignalLike | undefined }, callback: (answer: string) => void): void;
    pause(): this;
    resume(): this;
    write(data: string | null | undefined, key?: Record<string, unknown>): void;
    close(): void;
    [Symbol.asyncIterator](): AsyncIterableIterator<string>;
  }

  export class Readline {
    constructor(stream: NodeJS.WritableStream);
    clearLine(dir: -1 | 0 | 1): this;
    clearScreenDown(): this;
    cursorTo(x: number, y?: number): this;
    moveCursor(dx: number, dy: number): this;
    rollback(): this;
    commit(): Promise<void>;
  }

  export function createInterface(
    input: NodeJS.ReadableStream,
    output?: NodeJS.WritableStream,
    completer?: (line: string) => [string[], string],
    terminal?: boolean,
  ): Interface;
  export function createInterface(options: ReadLineOptions): Interface;
  export function clearLine(stream: NodeJS.WritableStream, dir: -1 | 0 | 1, callback?: () => void): boolean;
  export function clearScreenDown(stream: NodeJS.WritableStream, callback?: () => void): boolean;
  export function cursorTo(stream: NodeJS.WritableStream, x: number, y?: number | (() => void), callback?: () => void): boolean;
  export function moveCursor(stream: NodeJS.WritableStream, dx: number, dy: number, callback?: () => void): boolean;
  export function emitKeypressEvents(stream: NodeJS.ReadableStream, readlineInterface?: Interface): void;

  export const promises: typeof import("node:readline/promises");

  const readline: Omit<typeof import("node:readline"), "default">;
  export default readline;
}

declare module "readline" {
  export * from "node:readline";
  export { default } from "node:readline";
}

declare module "node:readline/promises" {
  import { EventEmitter } from "node:events";
  import { ReadLineOptions, Readline } from "node:readline";

  export { Readline };

  export class Interface extends EventEmitter {
    readonly line: string;
    readonly cursor: number;
    readonly terminal: boolean;
    readonly closed: boolean;
    setPrompt(prompt: string): void;
    getPrompt(): string;
    prompt(preserveCursor?: boolean): void;
    question(query: string, options?: { signal?: NodeJS.AbortSignalLike | undefined }): Promise<string>;
    pause(): this;
    resume(): this;
    write(data: string | null | undefined, key?: Record<string, unknown>): void;
    close(): void;
    [Symbol.asyncIterator](): AsyncIterableIterator<string>;
  }

  export function createInterface(
    input: NodeJS.ReadableStream,
    output?: NodeJS.WritableStream,
    completer?: (line: string) => [string[], string],
    terminal?: boolean,
  ): Interface;
  export function createInterface(options: ReadLineOptions): Interface;

  const readlinePromises: Omit<typeof import("node:readline/promises"), "default">;
  export default readlinePromises;
}

declare module "readline/promises" {
  export * from "node:readline/promises";
  export { default } from "node:readline/promises";
}

// ---------------------------------------------------------------------------
// node:sqlite
// ---------------------------------------------------------------------------

declare module "node:sqlite" {
  import type { URL } from "node:url";
  export type SQLInputValue = null | number | bigint | string | NodeJS.ArrayBufferView;
  export type SQLOutputValue = null | number | bigint | string | Uint8Array;
  export type SupportedValueType = SQLInputValue;

  export interface DatabaseSyncOptions {
    open?: boolean | undefined;
    readOnly?: boolean | undefined;
    enableForeignKeyConstraints?: boolean | undefined;
    enableDoubleQuotedStringLiterals?: boolean | undefined;
    allowExtension?: boolean | undefined;
    timeout?: number | undefined;
    readBigInts?: boolean | undefined;
    returnArrays?: boolean | undefined;
    allowBareNamedParameters?: boolean | undefined;
    allowUnknownNamedParameters?: boolean | undefined;
    defensive?: boolean | undefined;
  }

  export interface StatementResultingChanges {
    changes: number | bigint;
    lastInsertRowid: number | bigint;
  }

  export interface StatementColumnMetadata {
    column: string | null;
    database: string | null;
    name: string;
    table: string | null;
    type: string | null;
  }

  export interface SerializeOptions {
    name?: string | undefined;
  }

  export interface BackupOptions {
    source?: string | undefined;
    target?: string | undefined;
    rate?: number | undefined;
    progress?: ((progressInfo: { totalPages: number; remainingPages: number }) => void) | undefined;
  }

  export class StatementSync {
    readonly sourceSQL: string;
    readonly expandedSQL: string | null;
    all(...anonymousParameters: SQLInputValue[]): Record<string, SQLOutputValue>[];
    all(namedParameters: Record<string, SQLInputValue>, ...anonymousParameters: SQLInputValue[]): Record<string, SQLOutputValue>[];
    get(...anonymousParameters: SQLInputValue[]): Record<string, SQLOutputValue> | undefined;
    get(namedParameters: Record<string, SQLInputValue>, ...anonymousParameters: SQLInputValue[]): Record<string, SQLOutputValue> | undefined;
    run(...anonymousParameters: SQLInputValue[]): StatementResultingChanges;
    run(namedParameters: Record<string, SQLInputValue>, ...anonymousParameters: SQLInputValue[]): StatementResultingChanges;
    iterate(...anonymousParameters: SQLInputValue[]): IterableIterator<Record<string, SQLOutputValue>>;
    iterate(namedParameters: Record<string, SQLInputValue>, ...anonymousParameters: SQLInputValue[]): IterableIterator<Record<string, SQLOutputValue>>;
    columns(): StatementColumnMetadata[];
    setAllowBareNamedParameters(enabled: boolean): void;
    setAllowUnknownNamedParameters(enabled: boolean): void;
    setReadBigInts(enabled: boolean): void;
    setReturnArrays(enabled: boolean): void;
    close(): void;
  }

  export class SQLTagStore {
    readonly db: DatabaseSync;
    readonly capacity: number;
    readonly size: number;
    clear(): void;
    all(strings: TemplateStringsArray, ...values: SQLInputValue[]): Record<string, SQLOutputValue>[];
    get(strings: TemplateStringsArray, ...values: SQLInputValue[]): Record<string, SQLOutputValue> | undefined;
    run(strings: TemplateStringsArray, ...values: SQLInputValue[]): StatementResultingChanges;
    iterate(strings: TemplateStringsArray, ...values: SQLInputValue[]): IterableIterator<Record<string, SQLOutputValue>>;
  }

  export class Session {
    changeset(): Uint8Array;
    patchset(): Uint8Array;
    close(): void;
  }

  export class DatabaseSync {
    constructor(location: string | Buffer | URL, options?: DatabaseSyncOptions);
    readonly isOpen: boolean;
    readonly isTransaction: boolean;
    open(): void;
    close(): void;
    exec(sql: string): void;
    prepare(sql: string): StatementSync;
    location(dbName?: string): string | null;
    enableDefensive(active: boolean): void;
    enableLoadExtension(allow: boolean): void;
    loadExtension(path: string, entryPoint?: string): void;
    serialize(options?: SerializeOptions): Uint8Array;
    deserialize(buffer: NodeJS.ArrayBufferView, options?: SerializeOptions): void;
    createTagStore(maxSize?: number): SQLTagStore;
  }

  export function backup(sourceDb: DatabaseSync, path: string | Buffer | URL, options?: BackupOptions): Promise<number>;

  export const constants: {
    readonly SQLITE_CHANGESET_OMIT: number;
    readonly SQLITE_CHANGESET_REPLACE: number;
    readonly SQLITE_CHANGESET_ABORT: number;
    readonly SQLITE_CHANGESET_DATA: number;
    readonly SQLITE_CHANGESET_NOTFOUND: number;
    readonly SQLITE_CHANGESET_CONFLICT: number;
    readonly SQLITE_CHANGESET_CONSTRAINT: number;
    readonly SQLITE_CHANGESET_FOREIGN_KEY: number;
    readonly SQLITE_OK: number;
    readonly SQLITE_DENY: number;
    readonly SQLITE_IGNORE: number;
    readonly SQLITE_CREATE_INDEX: number;
    readonly SQLITE_CREATE_TABLE: number;
    readonly SQLITE_CREATE_TEMP_INDEX: number;
    readonly SQLITE_CREATE_TEMP_TABLE: number;
    readonly SQLITE_CREATE_TEMP_TRIGGER: number;
    readonly SQLITE_CREATE_TEMP_VIEW: number;
    readonly SQLITE_CREATE_TRIGGER: number;
    readonly SQLITE_CREATE_VIEW: number;
    readonly SQLITE_DELETE: number;
    readonly SQLITE_DROP_INDEX: number;
    readonly SQLITE_DROP_TABLE: number;
    readonly SQLITE_DROP_TEMP_INDEX: number;
    readonly SQLITE_DROP_TEMP_TABLE: number;
    readonly SQLITE_DROP_TEMP_TRIGGER: number;
    readonly SQLITE_DROP_TEMP_VIEW: number;
    readonly SQLITE_DROP_TRIGGER: number;
    readonly SQLITE_DROP_VIEW: number;
    readonly SQLITE_INSERT: number;
    readonly SQLITE_PRAGMA: number;
    readonly SQLITE_READ: number;
    readonly SQLITE_SELECT: number;
    readonly SQLITE_TRANSACTION: number;
    readonly SQLITE_UPDATE: number;
    readonly SQLITE_ATTACH: number;
    readonly SQLITE_DETACH: number;
    readonly SQLITE_ALTER_TABLE: number;
    readonly SQLITE_REINDEX: number;
    readonly SQLITE_ANALYZE: number;
    readonly SQLITE_CREATE_VTABLE: number;
    readonly SQLITE_DROP_VTABLE: number;
    readonly SQLITE_FUNCTION: number;
    readonly SQLITE_SAVEPOINT: number;
    readonly SQLITE_COPY: number;
    readonly SQLITE_RECURSIVE: number;
  };

  const sqlite: Omit<typeof import("node:sqlite"), "default">;
  export default sqlite;
}

declare module "sqlite" {
  export * from "node:sqlite";
  export { default } from "node:sqlite";
}

// ---------------------------------------------------------------------------
// node:wasi
// ---------------------------------------------------------------------------

declare module "node:wasi" {
  export interface WASIOptions {
    version: "preview1" | "unstable";
    args?: string[] | undefined;
    env?: Record<string, string | undefined> | undefined;
    preopens?: Record<string, string> | undefined;
    returnOnExit?: boolean | undefined;
    stdin?: number | undefined;
    stdout?: number | undefined;
    stderr?: number | undefined;
  }

  export interface FinalizeBindingsOptions {
    memory?: unknown;
  }

  export class WASI {
    constructor(options: WASIOptions);
    readonly wasiImport: Record<string, (...args: unknown[]) => unknown>;
    getImportObject(): Record<string, Record<string, (...args: unknown[]) => unknown>>;
    finalizeBindings(instance: object, options?: FinalizeBindingsOptions): void;
    start(instance: object): number;
    initialize(instance: object): void;
  }

  const wasi: Omit<typeof import("node:wasi"), "default">;
  export default wasi;
}

declare module "wasi" {
  export * from "node:wasi";
  export { default } from "node:wasi";
}
