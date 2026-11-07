var thenKeys = Reflect.ownKeys(Promise.prototype.then);
if (thenKeys.join(',') !== 'length,name' || Promise.prototype.then.length !== 2 || Promise.prototype.then.name !== 'then') throw new Error('then metadata order');
