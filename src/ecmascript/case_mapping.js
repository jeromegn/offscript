// Unicode 17.0 default case mapping: installs the native methods and the
// locale variants, which use the default mappings.
(function () {
  var defineProperty = Object.defineProperty;
  var stringPrototype = String.prototype;
  var TypeErrorIntrinsic = TypeError;
  var callFunction = __es.invoke;
  // String.prototype.toUpperCase and toLowerCase are native built-ins
  // (String_toUpperCase and String_toLowerCase in vendor/jawsm/src/wasm.rs):
  // one-byte strings that stay one byte take fs_string_case_fast, everything
  // else the Unicode 17 tables (fs_string_case_general). Neither calls the
  // generic functions given here.
  var caseMethod = JAWSM.StringCaseMethod;
  var toUpperCase = ({ toUpperCase() {
    'use strict';
    throw new TypeErrorIntrinsic('String.prototype.toUpperCase: unreachable');
  }}).toUpperCase;
  var toLowerCase = ({ toLowerCase() {
    'use strict';
    throw new TypeErrorIntrinsic('String.prototype.toLowerCase: unreachable');
  }}).toLowerCase;

  toUpperCase = caseMethod(0, toUpperCase);
  toLowerCase = caseMethod(1, toLowerCase);

  // No locale-specific tailoring is implemented, so the locale-sensitive
  // methods use the default mappings (the locales argument is ignored).
  var toLocaleUpperCase = ({ toLocaleUpperCase() {
    'use strict';
    return callFunction(toUpperCase, this);
  }}).toLocaleUpperCase;

  var toLocaleLowerCase = ({ toLocaleLowerCase() {
    'use strict';
    return callFunction(toLowerCase, this);
  }}).toLocaleLowerCase;

  defineProperty(stringPrototype, 'toUpperCase', {
    value: toUpperCase, writable: true, enumerable: false, configurable: true
  });
  defineProperty(stringPrototype, 'toLowerCase', {
    value: toLowerCase, writable: true, enumerable: false, configurable: true
  });
  defineProperty(stringPrototype, 'toLocaleUpperCase', {
    value: toLocaleUpperCase, writable: true, enumerable: false, configurable: true
  });
  defineProperty(stringPrototype, 'toLocaleLowerCase', {
    value: toLocaleLowerCase, writable: true, enumerable: false, configurable: true
  });
}());
