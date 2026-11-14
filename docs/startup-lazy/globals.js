(function () {
  console.log(JSON.stringify(Object.getOwnPropertyNames(globalThis).map(function (name) {
    var d = Object.getOwnPropertyDescriptor(globalThis, name);
    return {name:name, enumerable:d.enumerable, configurable:d.configurable,
      kind:('value' in d ? 'data' : 'accessor'), writable:d.writable};
  })));
})();
