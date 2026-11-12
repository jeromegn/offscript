setTimeout(function () {
  var message = 'nested ok';
  setTimeout(function () { console.log(message); }, 0);
}, 0);
