var disposed = 0;
var immutable = false;
{
  using resource = { [Symbol.dispose]() { disposed++; } };
  try { resource = null; }
  catch (error) { immutable = error instanceof TypeError; }
  if (disposed !== 0) throw new Error('resource disposed early');
}
if (!immutable || disposed !== 1) throw new Error('resource binding or disposal');
print('resource binding ok');
