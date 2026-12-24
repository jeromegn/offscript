// Declarations for the implemented HTTP subset, not lib.dom in its entirety.
declare class ByteBuffer {
  constructor(size: number); readonly byteLength: number;
  get(index: number): number; set(index: number, value: number): void;
  slice(start?: number, end?: number): ByteBuffer; copy(): ByteBuffer;
  static concat(parts: ByteBuffer[]): ByteBuffer;
}
declare class TextEncoder {
  readonly encoding:'utf-8';
  encode(text?:string):Uint8Array<ArrayBuffer>;
  encodeInto(text:string,destination:Uint8Array):{read:number;written:number};
}
declare class TextDecoder { decode(bytes?: ByteBuffer | ArrayBuffer | ArrayBufferView): string; }
type HeaderInit = Headers | Record<string,string> | [string,string][];
declare class Headers {
  constructor(init?: HeaderInit);
  get(name:string): string|null; set(name:string,value:string): void;
  append(name:string,value:string): void; delete(name:string):void; has(name:string):boolean;
  forEach(callback:(value:string,name:string,headers:Headers)=>void):void;
}
declare class DOMException extends Error {constructor(message?:string,name?:string); readonly code:number;}
declare class AbortSignal {
  readonly aborted:boolean; readonly reason:unknown;
  throwIfAborted():void;
  addEventListener(type:'abort',listener:(event:{type:'abort';target:AbortSignal})=>void,options?:{once?:boolean}):void;
  removeEventListener(type:'abort',listener:(event:{type:'abort';target:AbortSignal})=>void):void;
  static abort(reason?:unknown):AbortSignal; static timeout(milliseconds:number):AbortSignal;
  static any(signals:Iterable<AbortSignal>):AbortSignal;
}
declare class AbortController {readonly signal:AbortSignal; abort(reason?:unknown):void;}
declare function setTimeout(callback:(...args:any[])=>void,delay?:number,...args:any[]):number;
declare function clearTimeout(id?:number):void;
declare class URLSearchParams implements Iterable<[string,string]> {
  constructor(init?:string|Record<string,string>|Iterable<[string,string]>);
  readonly size:number; append(name:string,value:string):void;
  get(name:string):string|null; getAll(name:string):string[];
  has(name:string,value?:string):boolean; delete(name:string,value?:string):void;
  set(name:string,value:string):void; sort():void; toString():string;
  keys():IterableIterator<string>; values():IterableIterator<string>; entries():IterableIterator<[string,string]>;
  [Symbol.iterator]():IterableIterator<[string,string]>;
  forEach(callback:(value:string,key:string,parent:URLSearchParams)=>void,thisArg?:unknown):void;
}
declare class URL {
  constructor(input:string|URL,base?:string|URL);
  href:string;readonly origin:string;protocol:string;username:string;password:string;
  host:string;hostname:string;port:string;pathname:string;search:string;hash:string;
  readonly searchParams:URLSearchParams;toString():string;toJSON():string;
  static canParse(input:string|URL,base?:string|URL):boolean;
  static parse(input:string|URL,base?:string|URL):URL|null;
}
type BlobPart = string | ArrayBuffer | ArrayBufferView | Blob;
interface BlobOptions {type?:string;endings?:'transparent'|'native';}
declare class Blob {
  constructor(parts?:Iterable<BlobPart>,options?:BlobOptions);
  readonly size:number;readonly type:string;
  arrayBuffer():Promise<ArrayBuffer>;bytes():Promise<Uint8Array<ArrayBuffer>>;text():Promise<string>;
  stream():ReadableStream<Uint8Array<ArrayBuffer>>;
  slice(start?:number,end?:number,type?:string):Blob;
}
declare class File extends Blob {
  constructor(parts:Iterable<BlobPart>,name:string,options?:BlobOptions & {lastModified?:number});
  readonly name:string;readonly lastModified:number;readonly webkitRelativePath:string;
}
type FormDataEntryValue = string | File;
declare class FormData implements Iterable<[string,FormDataEntryValue]> {
  append(name:string,value:string|Blob):void;append(name:string,value:Blob,filename:string):void;
  set(name:string,value:string|Blob):void;set(name:string,value:Blob,filename:string):void;
  get(name:string):FormDataEntryValue|null;getAll(name:string):FormDataEntryValue[];
  has(name:string):boolean;delete(name:string):void;
  forEach(callback:(value:FormDataEntryValue,name:string,parent:FormData)=>void,thisArg?:unknown):void;
  keys():IterableIterator<string>;values():IterableIterator<FormDataEntryValue>;
  entries():IterableIterator<[string,FormDataEntryValue]>;
  [Symbol.iterator]():IterableIterator<[string,FormDataEntryValue]>;
}
type BodyReadResult<R = ByteBuffer> = {done:false;value:R} | {done:true;value?:undefined};
interface BodyReader<R = ByteBuffer> {read():Promise<BodyReadResult<R>>;cancel(reason?:unknown):Promise<void>;releaseLock():void;}
interface StreamController<R = ByteBuffer> {enqueue(chunk:R):void;close():void;error(reason?:unknown):void;readonly desiredSize:number|null;}
interface QueuingStrategy<T> {highWaterMark?:number;size?:(chunk:T)=>number;}
interface PipeOptions {preventAbort?:boolean;preventCancel?:boolean;preventClose?:boolean;signal?:AbortSignal;}
interface ReadableWritablePair<R,W> {readonly readable:ReadableStream<R>;readonly writable:WritableStream<W>;}
interface ReadableBody<R,P = R> extends AsyncIterable<R> {
  readonly locked:boolean;getReader():BodyReader<R>;cancel(reason?:unknown):Promise<void>;
  pipeTo(destination:WritableStream<P>,options?:PipeOptions):Promise<void>;
  pipeThrough<T>(transform:ReadableWritablePair<T,P>,options?:PipeOptions):ReadableStream<T>;
  tee():[ReadableStream<P>,ReadableStream<P>];
  values(options?:{preventCancel?:boolean}):AsyncIterableIterator<R>;
  [Symbol.asyncIterator]():AsyncIterableIterator<R>;
}
interface ReadableStream<R = ByteBuffer | Uint8Array> extends ReadableBody<R> {}
declare var ReadableStream: {
  new<R = ByteBuffer | Uint8Array>(source?:{
    start?:(controller:StreamController<R>)=>void|Promise<void>;
    pull?:(controller:StreamController<R>)=>void|Promise<void>;
    cancel?:(reason:unknown)=>void|Promise<void>;
  },strategy?:QueuingStrategy<R>):ReadableStream<R>;
};
interface WritableStreamDefaultController {error(reason?:unknown):void;readonly signal:AbortSignal;}
interface WritableStreamDefaultWriter<W> {
  readonly ready:Promise<void>;readonly closed:Promise<void>;readonly desiredSize:number|null;
  write(value:W):Promise<void>;close():Promise<void>;abort(reason?:unknown):Promise<void>;releaseLock():void;
}
declare class WritableStream<W = unknown> {
  constructor(sink?:{
    start?:(controller:WritableStreamDefaultController)=>void|Promise<void>;
    write?:(chunk:W,controller:WritableStreamDefaultController)=>void|Promise<void>;
    close?:()=>void|Promise<void>;abort?:(reason?:unknown)=>void|Promise<void>;
  },strategy?:QueuingStrategy<W>);
  readonly locked:boolean;getWriter():WritableStreamDefaultWriter<W>;
  close():Promise<void>;abort(reason?:unknown):Promise<void>;
}
interface TransformStreamDefaultController<O> {
  enqueue(chunk:O):void;terminate():void;error(reason?:unknown):void;readonly desiredSize:number|null;
}
declare class TransformStream<I = unknown,O = I> {
  constructor(transformer?:{
    start?:(controller:TransformStreamDefaultController<O>)=>void|Promise<void>;
    transform?:(chunk:I,controller:TransformStreamDefaultController<O>)=>void|Promise<void>;
    flush?:(controller:TransformStreamDefaultController<O>)=>void|Promise<void>;
  },writableStrategy?:QueuingStrategy<I>,readableStrategy?:QueuingStrategy<O>);
  readonly readable:ReadableStream<O>;readonly writable:WritableStream<I>;
}
declare class TextEncoderStream {
  readonly readable:ReadableStream<Uint8Array<ArrayBuffer>>;readonly writable:WritableStream<string>;
}
declare class TextDecoderStream {
  constructor(label?:string,options?:{fatal?:boolean;ignoreBOM?:boolean});
  readonly readable:ReadableStream<string>;readonly writable:WritableStream<ArrayBuffer | ArrayBufferView>;
}
type BodyInit = string | ArrayBuffer | ArrayBufferView | ByteBuffer | Blob | FormData | URLSearchParams | ReadableStream | ReadableBody<ByteBuffer,Uint8Array>;
interface RequestInit {method?:string;headers?:HeaderInit;body?:BodyInit|null;signal?:AbortSignal;}
interface ResponseInit {status?:number;headers?:HeaderInit;}
declare class Request {
  constructor(url:string|URL,init?:RequestInit);readonly url:string;readonly method:string;
  readonly headers:Headers;readonly signal:AbortSignal;readonly body:ReadableBody<ByteBuffer,Uint8Array>;readonly bodyUsed:boolean;
  arrayBuffer():Promise<ArrayBuffer>;blob():Promise<Blob>;formData():Promise<FormData>;
  bytes():Promise<ByteBuffer>;text():Promise<string>;json():Promise<unknown>;
}
declare class Response {
  constructor(body?:BodyInit|null,init?:ResponseInit);
  readonly status:number;readonly ok:boolean;readonly headers:Headers;readonly body:ReadableBody<ByteBuffer,Uint8Array>;readonly bodyUsed:boolean;
  arrayBuffer():Promise<ArrayBuffer>;blob():Promise<Blob>;formData():Promise<FormData>;
  bytes():Promise<ByteBuffer>;text():Promise<string>;json():Promise<unknown>;
  static json(value:unknown,init?:ResponseInit):Response;
}
declare function fetch(url:string|URL|Request,init?:RequestInit):Promise<Response>;
declare function serve(handler:(request:Request)=>Response|Promise<Response>):void;
/** The event passed to `addEventListener('fetch', ...)` listeners. */
interface FetchEvent {
  readonly type:'fetch';readonly request:Request;
  respondWith(response:Response|Promise<Response>):void;waitUntil(promise:Promise<unknown>):void;
}
/** The shape of `export default { fetch(request) { ... } }` (WinterCG / Workers style). */
interface ExportedHandler {fetch(request:Request):Response|Promise<Response>;}
declare function addEventListener(type:'fetch',listener:((event:FetchEvent)=>void)|{handleEvent(event:FetchEvent):void}):void;
declare function removeEventListener(type:'fetch',listener:((event:FetchEvent)=>void)|{handleEvent(event:FetchEvent):void}):void;
declare var self:typeof globalThis;
