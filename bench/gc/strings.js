// String building: appends, templates, split and join.
var N = 400;
(function () {
  var total = 0;
  for (var round = 0; round < N; round++) {
    var s = '';
    for (var j = 0; j < 500; j++) s += `<li id="${j}">item ${round}</li>`;
    var parts = s.split('</li>');
    total += s.length + parts.length + parts.join('|').length;
  }
  console.log(total);
})();
