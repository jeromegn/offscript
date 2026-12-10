// Declarations for the implemented HTTP subset, not lib.dom in its entirety.
declare class ByteBuffer {
  constructor(size: number); readonly byteLength: number;
  get(index: number): number; set(index: number, value: number): void;
  slice(start?: number, end?: number): ByteBuffer; copy(): ByteBuffer;
  static concat(parts: ByteBuffer[]): ByteBuffer;
}
declare class TextEncoder { encode(text?: string): ByteBuffer; }
declare class TextDecoder { decode(bytes?: ByteBuffer): string; }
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
type BodyReadResult = {done:false;value:ByteBuffer} | {done:true;value?:undefined};
interface BodyReader {read():Promise<BodyReadResult>;cancel(reason?:unknown):Promise<void>;releaseLock():void;}
interface StreamController {enqueue(bytes:ByteBuffer):void;close():void;error(reason?:unknown):void;readonly desiredSize:number;}
declare class ReadableStream {
  constructor(source?:{start?:(controller:StreamController)=>void|Promise<void>;pull?:(controller:StreamController)=>void|Promise<void>;cancel?:(reason:unknown)=>void|Promise<void>});
  readonly locked:boolean;getReader():BodyReader;cancel(reason?:unknown):Promise<void>;
}
interface RequestInit {method?:string;headers?:HeaderInit;body?:string|ByteBuffer|ReadableStream|null;signal?:AbortSignal;}
interface ResponseInit {status?:number;headers?:HeaderInit;}
declare class Request {
  constructor(url:string|URL,init?:RequestInit);readonly url:string;readonly method:string;
  readonly headers:Headers;readonly signal:AbortSignal;readonly body:ReadableStream;readonly bodyUsed:boolean;
  bytes():Promise<ByteBuffer>;text():Promise<string>;json():Promise<unknown>;
}
declare class Response {
  constructor(body?:string|ByteBuffer|ReadableStream|null,init?:ResponseInit);
  readonly status:number;readonly ok:boolean;readonly headers:Headers;readonly body:ReadableStream;readonly bodyUsed:boolean;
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
