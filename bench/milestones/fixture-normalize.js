// Common host normalization, before the inert shim. GlobalDeclarationInstantiation
// has already created var/function bindings in both engines. Do not request
// configurable:true on a non-configurable script var binding.
var __ms_fixture_names = __FIXTURE_GLOBAL_NAMES__;
for (var __ms_fi=0;__ms_fi<__ms_fixture_names.length;__ms_fi++) {
  var __ms_fk=__ms_fixture_names[__ms_fi];
  Object.defineProperty(globalThis,__ms_fk,{
    value:globalThis[__ms_fk],writable:true,enumerable:true,configurable:false
  });
}
