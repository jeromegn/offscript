// node:v8 — V8 compatibility surface (heap statistics, startupSnapshot,
// serialize/deserialize structured binary format).
// Zero RegExp literals (runtime source rule).
import { Buffer } from 'node:buffer';

const core = __es.node_core;
const { makeNodeError } = core.errors;

export function cachedDataVersionTag() {
  return 0x0f0f0001;
}

export function getHeapStatistics() {
  return {
    total_heap_size: 0,
    total_heap_size_executable: 0,
    total_physical_size: 0,
    total_available_size: 0,
    used_heap_size: 0,
    heap_size_limit: 0,
    malloced_memory: 0,
    peak_malloced_memory: 0,
    does_zap_garbage: 0,
    number_of_native_contexts: 1,
    number_of_detached_contexts: 0,
    total_global_handles_size: 0,
    used_global_handles_size: 0,
    external_memory: 0,
  };
}

export function getHeapSpaceStatistics() {
  return [];
}

export function getHeapCodeStatistics() {
  return {
    code_and_metadata_size: 0,
    bytecode_and_metadata_size: 0,
    external_script_source_size: 0,
    cpu_profiler_metadata_size: 0,
  };
}

export function setFlagsFromString(_flags) {}
export function takeCoverage() {}
export function stopCoverage() {}

export const startupSnapshot = Object.freeze({
  addSerializeCallback(_callback, _data) {
    throw makeNodeError(Error, 'ERR_NOT_BUILDING_SNAPSHOT', 'Cannot add serialize callback when not building snapshot');
  },
  addDeserializeCallback(_callback, _data) {
    throw makeNodeError(Error, 'ERR_NOT_BUILDING_SNAPSHOT', 'Cannot add deserialize callback when not building snapshot');
  },
  setDeserializeMainFunction(_callback, _data) {
    throw makeNodeError(Error, 'ERR_NOT_BUILDING_SNAPSHOT', 'Cannot set deserialize main function when not building snapshot');
  },
  isBuildingSnapshot() {
    return false;
  },
});

// Compact binary serializer/deserializer for in-process v8.serialize/deserialize.
const TAG_UNDEF = 1;
const TAG_NULL = 2;
const TAG_TRUE = 3;
const TAG_FALSE = 4;
const TAG_NUM = 5;
const TAG_STR = 6;
const TAG_BIGINT = 7;
const TAG_DATE = 8;
const TAG_REGEXP = 9;
const TAG_BUFFER = 10;
const TAG_UINT8ARRAY = 11;
const TAG_ARRAYBUFFER = 12;
const TAG_ARRAY = 13;
const TAG_OBJECT = 14;
const TAG_MAP = 15;
const TAG_SET = 16;
const TAG_REF = 17;

export class Serializer {
  constructor() {
    this._chunks = [];
    this._seen = new Map();
    this._nextId = 0;
  }

  writeHeader() {
    this._chunks.push(Buffer.from([0xff, 0x0f]));
  }

  writeUint32(value) {
    const b = Buffer.allocUnsafe(4);
    b.writeUInt32LE(value >>> 0, 0);
    this._chunks.push(b);
  }

  writeDouble(value) {
    const b = Buffer.allocUnsafe(8);
    b.writeDoubleLE(Number(value), 0);
    this._chunks.push(b);
  }

  writeRawBytes(buffer) {
    const b = Buffer.isBuffer(buffer)
      ? Buffer.from(buffer)
      : Buffer.from(buffer.buffer, buffer.byteOffset, buffer.byteLength);
    this._chunks.push(b);
  }

  _writeTag(tag) {
    this._chunks.push(Buffer.from([tag]));
  }

  _writeStr(s) {
    const buf = Buffer.from(s, 'utf8');
    this.writeUint32(buf.byteLength);
    this._chunks.push(buf);
  }

  writeValue(value) {
    if (value === undefined) { this._writeTag(TAG_UNDEF); return; }
    if (value === null) { this._writeTag(TAG_NULL); return; }
    const t = typeof value;
    if (t === 'boolean') { this._writeTag(value ? TAG_TRUE : TAG_FALSE); return; }
    if (t === 'number') { this._writeTag(TAG_NUM); this.writeDouble(value); return; }
    if (t === 'string') { this._writeTag(TAG_STR); this._writeStr(value); return; }
    if (t === 'bigint') { this._writeTag(TAG_BIGINT); this._writeStr(value.toString(10)); return; }
    if (t === 'function' || t === 'symbol') {
      throw makeNodeError(Error, 'ERR_INVALID_ARG_TYPE', `Cannot serialize ${t}`);
    }
    const existing = this._seen.get(value);
    if (existing !== undefined) {
      this._writeTag(TAG_REF);
      this.writeUint32(existing);
      return;
    }
    const id = this._nextId++;
    this._seen.set(value, id);

    if (value instanceof Date) {
      this._writeTag(TAG_DATE);
      this.writeDouble(value.getTime());
      return;
    }
    if (value instanceof RegExp) {
      this._writeTag(TAG_REGEXP);
      this._writeStr(value.source);
      this._writeStr(value.flags);
      return;
    }
    if (Buffer.isBuffer(value)) {
      this._writeTag(TAG_BUFFER);
      this.writeUint32(value.byteLength);
      this.writeRawBytes(value);
      return;
    }
    if (value instanceof Uint8Array) {
      this._writeTag(TAG_UINT8ARRAY);
      this.writeUint32(value.byteLength);
      this.writeRawBytes(value);
      return;
    }
    if (value instanceof ArrayBuffer) {
      this._writeTag(TAG_ARRAYBUFFER);
      this.writeUint32(value.byteLength);
      this.writeRawBytes(new Uint8Array(value));
      return;
    }
    if (Array.isArray(value)) {
      this._writeTag(TAG_ARRAY);
      this.writeUint32(value.length);
      for (let i = 0; i < value.length; i++) this.writeValue(value[i]);
      return;
    }
    if (value instanceof Map) {
      this._writeTag(TAG_MAP);
      this.writeUint32(value.size);
      for (const [k, v] of value) {
        this.writeValue(k);
        this.writeValue(v);
      }
      return;
    }
    if (value instanceof Set) {
      this._writeTag(TAG_SET);
      this.writeUint32(value.size);
      for (const v of value) this.writeValue(v);
      return;
    }
    const keys = Object.keys(value);
    this._writeTag(TAG_OBJECT);
    this.writeUint32(keys.length);
    for (let i = 0; i < keys.length; i++) {
      this._writeStr(keys[i]);
      this.writeValue(value[keys[i]]);
    }
  }

  releaseBuffer() {
    const out = Buffer.concat(this._chunks);
    this._chunks = [];
    this._seen.clear();
    this._nextId = 0;
    return out;
  }
}

export class Deserializer {
  constructor(buffer) {
    this._buf = Buffer.isBuffer(buffer)
      ? buffer
      : Buffer.from(buffer.buffer, buffer.byteOffset, buffer.byteLength);
    this._pos = 0;
    this._seen = [];
  }

  readHeader() {
    if (this._pos + 2 > this._buf.byteLength || this._buf[this._pos] !== 0xff) {
      throw new Error('Unable to deserialize cloned data.');
    }
    this._pos += 2;
    return true;
  }

  readUint32() {
    if (this._pos + 4 > this._buf.byteLength) throw new Error('Unexpected end of serialized buffer');
    const v = this._buf.readUInt32LE(this._pos);
    this._pos += 4;
    return v;
  }

  readDouble() {
    if (this._pos + 8 > this._buf.byteLength) throw new Error('Unexpected end of serialized buffer');
    const v = this._buf.readDoubleLE(this._pos);
    this._pos += 8;
    return v;
  }

  readRawBytes(length) {
    if (this._pos + length > this._buf.byteLength) throw new Error('Unexpected end of serialized buffer');
    const out = this._buf.subarray(this._pos, this._pos + length);
    this._pos += length;
    return out;
  }

  _readStr() {
    const len = this.readUint32();
    return this.readRawBytes(len).toString('utf8');
  }

  readValue() {
    if (this._pos >= this._buf.byteLength) throw new Error('Unexpected end of serialized buffer');
    const tag = this._buf[this._pos++];
    switch (tag) {
      case TAG_UNDEF: return undefined;
      case TAG_NULL: return null;
      case TAG_TRUE: return true;
      case TAG_FALSE: return false;
      case TAG_NUM: return this.readDouble();
      case TAG_STR: return this._readStr();
      case TAG_BIGINT: return BigInt(this._readStr());
      case TAG_REF: {
        const id = this.readUint32();
        return this._seen[id];
      }
      case TAG_DATE: {
        const d = new Date(this.readDouble());
        this._seen.push(d);
        return d;
      }
      case TAG_REGEXP: {
        const src = this._readStr();
        const flags = this._readStr();
        const r = new RegExp(src, flags);
        this._seen.push(r);
        return r;
      }
      case TAG_BUFFER: {
        const len = this.readUint32();
        const b = Buffer.from(this.readRawBytes(len));
        this._seen.push(b);
        return b;
      }
      case TAG_UINT8ARRAY: {
        const len = this.readUint32();
        const u = new Uint8Array(this.readRawBytes(len));
        this._seen.push(u);
        return u;
      }
      case TAG_ARRAYBUFFER: {
        const len = this.readUint32();
        const u = new Uint8Array(this.readRawBytes(len));
        this._seen.push(u.buffer);
        return u.buffer;
      }
      case TAG_ARRAY: {
        const len = this.readUint32();
        const arr = new Array(len);
        this._seen.push(arr);
        for (let i = 0; i < len; i++) arr[i] = this.readValue();
        return arr;
      }
      case TAG_MAP: {
        const len = this.readUint32();
        const m = new Map();
        this._seen.push(m);
        for (let i = 0; i < len; i++) {
          const k = this.readValue();
          const v = this.readValue();
          m.set(k, v);
        }
        return m;
      }
      case TAG_SET: {
        const len = this.readUint32();
        const s = new Set();
        this._seen.push(s);
        for (let i = 0; i < len; i++) s.add(this.readValue());
        return s;
      }
      case TAG_OBJECT: {
        const len = this.readUint32();
        const obj = {};
        this._seen.push(obj);
        for (let i = 0; i < len; i++) {
          const k = this._readStr();
          obj[k] = this.readValue();
        }
        return obj;
      }
      default:
        throw new Error(`Unable to deserialize cloned data (tag ${tag}).`);
    }
  }
}

export class DefaultSerializer extends Serializer {}
export class DefaultDeserializer extends Deserializer {}

export function serialize(value) {
  const ser = new DefaultSerializer();
  ser.writeHeader();
  ser.writeValue(value);
  return ser.releaseBuffer();
}

export function deserialize(buffer) {
  const des = new DefaultDeserializer(buffer);
  des.readHeader();
  return des.readValue();
}

const v8Exports = {
  cachedDataVersionTag,
  getHeapStatistics,
  getHeapSpaceStatistics,
  getHeapCodeStatistics,
  setFlagsFromString,
  takeCoverage,
  stopCoverage,
  startupSnapshot,
  Serializer,
  Deserializer,
  DefaultSerializer,
  DefaultDeserializer,
  serialize,
  deserialize,
};

export default v8Exports;
