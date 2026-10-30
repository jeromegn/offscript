// JSON round trips of a medium document.
var N = 150;
(function () {
  var users = [];
  for (var i = 0; i < 300; i++) {
    users.push({ id: i, name: 'user ' + i, score: i * 1.5, active: i % 3 == 0, tags: ['a', 'b' + i], address: { city: 'c' + (i % 17), zip: 10000 + i } });
  }
  var doc = { version: 3, users: users };
  var total = 0;
  for (var round = 0; round < N; round++) {
    var text = JSON.stringify(doc);
    var back = JSON.parse(text);
    total += text.length + back.users[round % 300].address.zip;
  }
  console.log(total);
})();
