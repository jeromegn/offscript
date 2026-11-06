function deleteCheck(actual, expected) {
  if (actual !== expected) throw Error('delete super ordering: ' + actual);
}
var deletes = [];
var deleteErrors = 0;
var uncoerced = { toString: function () { throw Error('key coerced'); } };
class DeleteBase {}
class DeleteDerived extends DeleteBase {
  constructor() {
    try { delete super[(deletes.push('before'), uncoerced)]; }
    catch (error) { deleteCheck(error instanceof ReferenceError, true); deleteErrors++; }
    super();
    try { (() => { delete super[(deletes.push('after'), uncoerced)]; })(); }
    catch (error) { deleteCheck(error instanceof ReferenceError, true); deleteErrors++; }
  }
  method() {
    try { delete super[(deletes.push('method'), uncoerced)]; }
    catch (error) { deleteCheck(error instanceof ReferenceError, true); deleteErrors++; }
  }
}
new DeleteDerived().method();
deleteCheck(deleteErrors, 3);
deleteCheck(deletes.join(','), 'after,method');
print('delete super without native work ok');
