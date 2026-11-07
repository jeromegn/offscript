use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn logical_assignment_applies_named_evaluation_to_anonymous_definitions() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var andFunction = true; andFunction &&= function () {};
      var orArrow = 0; orArrow ||= (() => 1);
      var nullishClass = null; nullishClass ??= class {};
      var classWithStaticName = 0;
      classWithStaticName ||= class {
        static observed = this.name;
        static name = 'static';
      };
      check(andFunction.name === 'andFunction', '&&= function name');
      check(orArrow.name === 'orArrow', '||= arrow name');
      check(nullishClass.name === 'nullishClass', '??= class name');
      check(classWithStaticName.observed === 'classWithStaticName', 'class name available during static initialization');
      check(classWithStaticName.name === 'static', 'static name field takes precedence');
      class StaticThisBinding {
        static direct = this;
        static arrowResult = (() => this)();
        static arrowFunction = () => this;
        static nestedArrow = () => () => this;
        static ordinaryFunction = function () { return this; };
        static { if (this !== StaticThisBinding) throw new Error('static block this'); }
      }
      check(StaticThisBinding.direct === StaticThisBinding, 'static field this is the constructor');
      check(StaticThisBinding.arrowResult === StaticThisBinding, 'arrow in static initializer captures constructor this');
      check(StaticThisBinding.arrowFunction() === StaticThisBinding, 'arrow field captures constructor this');
      check(StaticThisBinding.nestedArrow()() === StaticThisBinding, 'nested arrow preserves constructor this');
      var detachedStaticFunction = StaticThisBinding.ordinaryFunction;
      check(detachedStaticFunction() !== StaticThisBinding, 'ordinary nested function keeps its own this');
      function makeNestedStaticClass() {
        return class NestedStaticClass {
          static #privateValue = this;
          static readPrivateValue() { return this.#privateValue; }
          static { if (this !== NestedStaticClass) throw new Error('nested class static this'); }
        };
      }
      var nestedStaticClass = makeNestedStaticClass();
      check(nestedStaticClass.readPrivateValue() === nestedStaticClass, 'nested factory class initializes private static fields with its constructor this');
      class DeclarationSelfBinding {
        static self = DeclarationSelfBinding;
        static { if (DeclarationSelfBinding !== this) throw new Error('class declaration inner binding'); }
      }
      check(DeclarationSelfBinding.self === DeclarationSelfBinding, 'class declaration name is initialized before static initialization');
      var declarationOuterTdz = 'outer';
      var declarationOuterTdzCaught = false;
      try {
        {
          class InnerDeclaration {
            static value = declarationOuterTdz;
          }
          let declarationOuterTdz = 'inner';
        }
      } catch (error) {
        declarationOuterTdzCaught = error instanceof ReferenceError;
      }
      check(declarationOuterTdzCaught && declarationOuterTdz === 'outer', 'class declaration inner scope preserves outer TDZ');
      var declarationAbruptCaught = false;
      try {
        {
          class AbruptDeclaration {
            static field = (() => { throw new Error('declaration static failure'); })();
          }
        }
      } catch (error) {
        declarationAbruptCaught = error.message === 'declaration static failure';
      }
      check(declarationAbruptCaught, 'class declaration abrupt static initialization restores scope');
      class AfterDeclarationFailure { static self = AfterDeclarationFailure; }
      check(AfterDeclarationFailure.self === AfterDeclarationFailure, 'class declaration after failure sees its own binding');
      var failedDeclarationOuterRemainsTdz = false;
      try {
        class FailedDeclarationOuterTdz {
          static field = (() => { throw new Error('failed declaration'); })();
        }
      } catch (_) {}
      try {
        FailedDeclarationOuterTdz;
      } catch (error) {
        failedDeclarationOuterRemainsTdz = error instanceof ReferenceError;
      }
      check(failedDeclarationOuterRemainsTdz, 'abrupt class declaration does not initialize its outer binding');
      var classOrder = [];
      var orderedClass = 0;
      orderedClass ||= class {
        static { classOrder.push('block 1'); }
        static field = (classOrder.push('field'), 1);
        static { classOrder.push('block 2'); }
        static observed = this.method;
        static method() {}
      };
      check(classOrder.join(',') === 'block 1,field,block 2', 'static blocks and fields preserve source order');
      check(typeof orderedClass.observed === 'function' && orderedClass.observed === orderedClass.method, 'methods exist before static field initializers');
      var keyAndInitializationOrder = [];
      function classKey(label) { keyAndInitializationOrder.push(label); return label; }
      function staticValue(label) { keyAndInitializationOrder.push(label); return label; }
      class ComputedStaticOrder {
        static [classKey('key1')] = staticValue('field1');
        static { keyAndInitializationOrder.push('block'); }
        static [classKey('key2')] = staticValue('field2');
        static [classKey('methodKey')]() {}
      }
      check(keyAndInitializationOrder.join(',') === 'key1,key2,methodKey,field1,block,field2', 'computed keys run in class definition order before static initialization');
      var classWithStaticMethodName = 0;
      classWithStaticMethodName ||= class {
        static name() {}
        static observed = this.name;
      };
      check(classWithStaticMethodName.observed === classWithStaticMethodName.name, 'static method may replace inferred name');
      var nameDescriptor = Object.getOwnPropertyDescriptor(andFunction, 'name');
      check(!nameDescriptor.writable && !nameDescriptor.enumerable && nameDescriptor.configurable, 'inferred name descriptor');

      var andArrow = true; andArrow &&= (() => 2);
      var orFunction = 0; orFunction ||= function () {};
      var nullishFunction = null; nullishFunction ??= function () {};
      check(andArrow.name === 'andArrow', '&&= arrow name');
      check(orFunction.name === 'orFunction', '||= function name');
      check(nullishFunction.name === 'nullishFunction', '??= function name');
      var simpleAssignment;
      simpleAssignment = function () {};
      check(simpleAssignment.name === 'simpleAssignment', 'simple assignment named evaluation');

      let inferredVariableName = function () { return inferredVariableName; };
      var savedVariableFunction = inferredVariableName;
      inferredVariableName = 'outer binding updated';
      check(savedVariableFunction.name === 'inferredVariableName', 'variable initializer infers function name');
      check(savedVariableFunction() === 'outer binding updated', 'variable initializer does not create a private function name binding');
      let { inferredObjectBinding = function () { return inferredObjectBinding; } } = {};
      var savedObjectBindingFunction = inferredObjectBinding;
      inferredObjectBinding = 'object binding updated';
      check(savedObjectBindingFunction.name === 'inferredObjectBinding' && savedObjectBindingFunction() === 'object binding updated', 'destructuring default infers a name without a private binding');
      let [inferredArrayBinding = function () { return inferredArrayBinding; }] = [];
      var savedArrayBindingFunction = inferredArrayBinding;
      inferredArrayBinding = 'array binding updated';
      check(savedArrayBindingFunction.name === 'inferredArrayBinding' && savedArrayBindingFunction() === 'array binding updated', 'array default infers a name without a private binding');
      let inferredVariableClass = class { static observed = this.name; };
      check(inferredVariableClass.name === 'inferredVariableClass' && inferredVariableClass.observed === 'inferredVariableClass', 'variable initializer infers class name before static initialization');
      var forwardClassInitializerRead = forwardClassInitializer;
      var forwardClassInitializer = class { static observed = this.name; };
      check(forwardClassInitializerRead === undefined, 'class initializer leaves a forward var read undefined');
      check(forwardClassInitializer.name === 'forwardClassInitializer' && forwardClassInitializer.observed === 'forwardClassInitializer', 'var class initializer preserves inferred name and static initialization');

      var inferredPropertyName = 'outer property binding';
      var inferredObjectProperty = {
        inferredPropertyName: function () { return inferredPropertyName; }
      };
      check(inferredObjectProperty.inferredPropertyName.name === 'inferredPropertyName', 'object literal property infers function name');
      check(inferredObjectProperty.inferredPropertyName() === 'outer property binding', 'object literal inference does not create a private function name binding');
      var computedMethodKey = 'computedObjectMethod';
      var computedObjectMethod = { [computedMethodKey]() {} };
      var computedObjectGetter = { get [computedMethodKey]() { return 1; } };
      var computedObjectSetter = { set [computedMethodKey](value) { this.value = value; } };
      check(computedObjectMethod[computedMethodKey].name === computedMethodKey, 'computed method gets its function name');
      check(Object.getOwnPropertyDescriptor(computedObjectGetter, computedMethodKey).get.name === 'get ' + computedMethodKey, 'computed accessor gets its prefixed function name');
      check(Object.getOwnPropertyDescriptor(computedObjectSetter, computedMethodKey).set.name === 'set ' + computedMethodKey, 'computed setter gets its prefixed function name');
      var computedObjectClass = { [computedMethodKey]: class { static observed = this.name; } };
      check(computedObjectClass[computedMethodKey].name === computedMethodKey && computedObjectClass[computedMethodKey].observed === computedMethodKey, 'computed object property infers class name before static initialization');
      var computedSymbolKey = Symbol('description');
      var computedSymbolFunction = { [computedSymbolKey]: function () {} };
      check(computedSymbolFunction[computedSymbolKey].name === '[description]', 'computed symbol property infers bracketed function name');

      var sameNameExplicit;
      sameNameExplicit = function sameNameExplicit() { return sameNameExplicit; };
      check(sameNameExplicit.name === 'sameNameExplicit', 'explicit function name is retained');
      check(sameNameExplicit() === sameNameExplicit, 'explicit function keeps its self binding');
      var explicitGenerator = function* explicitGenerator() { yield explicitGenerator; };
      check(explicitGenerator.name === 'explicitGenerator', 'explicit generator name is retained');
      check(explicitGenerator().next().value === explicitGenerator, 'explicit generator keeps its self binding');
      var explicitAsyncFunction = async function explicitAsyncFunction() { return explicitAsyncFunction; };
      check(explicitAsyncFunction.name === 'explicitAsyncFunction', 'explicit async function name is retained');
      var anonymousOuterReference;
      anonymousOuterReference = function () { return anonymousOuterReference; };
      check(anonymousOuterReference.name === 'anonymousOuterReference', 'anonymous function receives inferred assignment name');
      check(anonymousOuterReference() === anonymousOuterReference, 'anonymous function resolves the outer assignment binding');

      var explicitClass;
      explicitClass ||= class ExplicitClass {
        static observed = this.name;
        static self = ExplicitClass;
      };
      check(explicitClass.name === 'ExplicitClass', 'explicit class name is retained');
      check(explicitClass.observed === 'ExplicitClass' && explicitClass.self === explicitClass, 'explicit class retains its inner name binding');
      var explicitClassNameDescriptor = Object.getOwnPropertyDescriptor(explicitClass, 'name');
      check(!explicitClassNameDescriptor.writable && !explicitClassNameDescriptor.enumerable && explicitClassNameDescriptor.configurable, 'explicit class name descriptor');
      var explicitFunctionNameDescriptor = Object.getOwnPropertyDescriptor(sameNameExplicit, 'name');
      check(!explicitFunctionNameDescriptor.writable && !explicitFunctionNameDescriptor.enumerable && explicitFunctionNameDescriptor.configurable, 'explicit function name descriptor');
      var lazyNamedFunction = function lazyNamedFunction() {};
      check(Object.getOwnPropertyNames(lazyNamedFunction).filter(function(key) { return key !== 'caller' && key !== 'arguments'; }).join(',') === 'length,name,prototype', 'materialized standard function property order');
      Object.defineProperty(lazyNamedFunction, 'name', { value: 'redefinedFunctionName' });
      check(lazyNamedFunction.name === 'redefinedFunctionName', 'lazy name materializes before descriptor mutation');
      delete lazyNamedFunction.name;
      check(!Object.prototype.hasOwnProperty.call(lazyNamedFunction, 'name'), 'lazy name can be deleted after materialization');
      check(typeof lazyNamedFunction.call === 'function', 'function prototype remains available after lazy-name materialization');
      var selfReferentialClass = class SelfReferentialClass {
        static self = SelfReferentialClass;
        static { if (SelfReferentialClass !== this) throw new Error('class expression inner binding'); }
      };
      check(selfReferentialClass.self === selfReferentialClass, 'class expression binding is initialized before static initialization');
      var outerClassTdz = 'outer';
      var outerClassTdzCaught = false;
      try {
        let outerClassTdz = class InnerClass { static value = outerClassTdz; };
      } catch (error) {
        outerClassTdzCaught = error instanceof ReferenceError;
      }
      check(outerClassTdzCaught && outerClassTdz === 'outer', 'class inner scope does not initialize an outer TDZ binding');
      var abruptClassCaught = false;
      try {
        class AbruptClassInitialization {
          static field = (() => { throw new Error('static field failure'); })();
        }
      } catch (error) {
        abruptClassCaught = error.message === 'static field failure';
      }
      check(abruptClassCaught, 'abrupt static initialization propagates its original error');
      var afterAbruptClass = 23;
      check(afterAbruptClass === 23, 'abrupt class evaluation restores the outer lexical scope');
      var skippedExplicitClass = class ExistingClass {};
      var explicitClassRhsEvaluations = 0;
      skippedExplicitClass ||= (() => { explicitClassRhsEvaluations++; return class Inner {}; })();
      check(explicitClassRhsEvaluations === 0 && skippedExplicitClass.name === 'ExistingClass', 'short circuit skips class RHS and inferred naming');

      var effects = 0, skipped = 0;
      skipped &&= function () { effects++; };
      check(skipped === 0 && effects === 0, 'short circuit does not evaluate or name RHS');
      console.log('logical assignment name evaluation ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "logical assignment name evaluation ok\n"
    );
}
