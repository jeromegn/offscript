// Digests generated with node:crypto createHash(algorithm).update(bytes).digest('base64').
(async function () {
  const a = 'sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=';
  const b = 'sha384-ywB1P0WjXou1oD1pmsZQBycsMqsO3tFjGotgWkP/W+2AhgcroefMI1i67KE0yCWn';
  const c = 'sha512-3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw==';
  const other = 'sha512-4lrDhF+MvhKAGi36WonUxV3EeQDztu3Jqe5ZDzwrkxL2ZdADnJOCi3tY8zlQvIF6CVWpxQAKjT4oBWnwh0XKaA==';
  const data = 'data:text/plain;base64,YWJj';
  const url = URL.createObjectURL(new Blob(['a', new Uint8Array([98]), 'c']));
  async function read(url, integrity, init) {
    try { const response = await fetch(url, {integrity, ...init}); console.log(response.status, await response.text()); }
    catch (e) { console.log(e.name); }
  }
  for (const u of [data, url]) {
    for (const integrity of [a, b, c, a + ' ' + other, other + ' ' + c, 'md5-ignored', b + '?foo']) {
      await read(u, integrity);
    }
  }
  await read(url, 'sha256-PiPoFgA5WUoziU9lZOGxNIu9egCI1CxKy3PurtWcAJ0=', {headers: {range: 'bytes=1-1'}});
  await read('data:,', 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=');
  await read(data, a, {method:'HEAD'});
  const large = new Uint8Array(2 * 1024 * 1024);
  large.set([97,98,99], 1000);
  const slice = URL.createObjectURL(new Blob([large]).slice(1000, 1003));
  await read(slice, 'SHA256-ungWv48Bz-pBQUDeXa4iI7ADYaOWF3qctBD_YfIAFa0');
  URL.revokeObjectURL(slice);
  URL.revokeObjectURL(url);
})();
