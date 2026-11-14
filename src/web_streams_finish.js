    constructors = {TransformStream, TransformStreamDefaultController, WritableStream, WritableStreamDefaultWriter, WritableStreamDefaultController, ByteLengthQueuingStrategy, CountQueuingStrategy, ReadableStream, ReadableStreamDefaultReader, ReadableStreamBYOBReader, ReadableStreamDefaultController, ReadableByteStreamController, ReadableStreamBYOBRequest};
    if (extraConstructors !== undefined) {
      define(constructors, 'TextEncoderStream', {value: extraConstructors.TextEncoderStream});
      define(constructors, 'TextDecoderStream', {value: extraConstructors.TextDecoderStream});
    }
    // Native public shells own names, tags and property attributes. Private
    // dispatch classes need no reflective walk or duplicate metadata objects.
    define(asyncIteratorPrototype.return, 'name', {value: 'return', configurable: true});
    define(ReadableStream.prototype, asyncIteratorSymbol, {value: ReadableStream.prototype.values, writable: true, configurable: true, enumerable: true});
    define(constructors, 'streams', {value: streams});
    return constructors;
  }
