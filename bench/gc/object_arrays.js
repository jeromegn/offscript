// Arrays of records rebuilt repeatedly; the previous array stays alive.
var N = 60;
(function () {
  var previous = [];
  var total = 0;
  for (var round = 0; round < N; round++) {
    var rows = [];
    for (var i = 0; i < 20000; i++) rows.push({ id: i, name: 'row', tags: [i, round] });
    total += rows.length + rows[rows.length - 1].tags[1] + previous.length;
    previous = rows;
  }
  console.log(total);
})();
