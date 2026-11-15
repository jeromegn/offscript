// Capability probes allocate only the namespace; class use fills the same object.
const namespace = WebAssembly;
const marker = {};
namespace.Module = marker;
delete namespace.Global;
namespace.extra = 17;
console.log('namespace', namespace === WebAssembly,
  Object.prototype.toString.call(namespace), 'Module' in namespace,
  'Global' in namespace, namespace.Module === marker);
const Instance = Reflect.get(namespace, 'Instance', {});
if (Instance !== namespace.Instance) throw new Error('getter owner changed with receiver');
console.log('materialized', namespace === WebAssembly, namespace.Module === marker,
  !('Global' in namespace), namespace.extra === 17, typeof Instance);
const validate = Object.getOwnPropertyDescriptor(namespace, 'validate');
console.log('descriptor', validate.enumerable, validate.configurable, validate.writable,
  typeof validate.value, validate.get === undefined);
Object.freeze(namespace);
console.log('frozen', Object.isFrozen(namespace), namespace.Module === marker);
