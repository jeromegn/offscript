console.log(new URL('/b', 'https://example.test/a').href);
console.log(new ReadableStream().locked);
console.log(new Response('ok').status, new Request('https://example.test/').method);
var original = {a: [1, 2]}; var copy = structuredClone(original); copy.a.push(3);
console.log(original.a.length, copy.a.length);
