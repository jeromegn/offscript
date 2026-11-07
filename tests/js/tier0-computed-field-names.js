var computedFieldSymbol = Symbol('field');
class ComputedFieldNames {
    ['arrow'] = () => {};
    [5] = () => {};
    ['asyncArrow'] = async () => {};
    [computedFieldSymbol] = function() {};
    ['named'] = function ExplicitName() {};
    ['klass'] = class { static observed = this.name; };
    static ['staticArrow'] = () => {};
}
var computedFields = new ComputedFieldNames();
if (computedFields.arrow.name !== 'arrow' || computedFields[5].name !== '5' || computedFields.asyncArrow.name !== 'asyncArrow' || computedFields[computedFieldSymbol].name !== '[field]' || computedFields.named.name !== 'ExplicitName' || computedFields.klass.name !== 'klass' || computedFields.klass.observed !== 'klass' || ComputedFieldNames.staticArrow.name !== 'staticArrow') throw new Error('computed field names');
