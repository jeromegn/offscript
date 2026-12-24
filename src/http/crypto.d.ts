interface SubtleCrypto {
  digest(algorithm: string | {name: string}, data: ArrayBuffer | ArrayBufferView): Promise<ArrayBuffer>;
}
interface Crypto {
  getRandomValues<T extends Int8Array | Uint8Array | Uint8ClampedArray | Int16Array | Uint16Array | Int32Array | Uint32Array | BigInt64Array | BigUint64Array>(array: T): T;
  randomUUID(): string;
  readonly subtle: SubtleCrypto;
}
declare const crypto: Crypto;
