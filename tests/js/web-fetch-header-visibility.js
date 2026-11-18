// Both transports receive a private request copy. Observe the caller's actual
// Headers object as well as Request clones made before and after dispatch.
(async function () {
  const url = 'https://example.test/';
  let options;
  if (typeof JAWSM !== 'undefined') {
    JAWSM.setFetchHandler(record => {
      function value(name) { return record.headers[record.headers.indexOf(name) + 1]; }
      if (value('accept') !== '*/*' || value('accept-language') !== '*' ||
          !record.headers.includes('user-agent') || value('content-length') !== '0') {
        throw Error('missing dispatch defaults');
      }
      return {status: 200};
    });
  } else {
    options = {dispatcher: {dispatch(_, handler) {
      handler.onConnect(() => {});
      handler.onHeaders(200, [], () => {}, 'OK');
      handler.onComplete([]);
      return true;
    }}};
  }
  const original = new Request(url, {method: 'POST', headers: {'Accept-Language': '*'}});
  const request = new Request(original);
  const clone = request.clone();
  function show(r) {
    console.log(['accept', 'accept-language', 'user-agent', 'content-length'].map(n => r.headers.get(n)).join('|'));
  }
  show(request);
  const pending = fetch(request, options);
  show(request);
  await pending;
  show(original);
  show(clone);
  show(request.clone());
})();
