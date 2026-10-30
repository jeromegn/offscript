// Octane's runBox2D() throws its world away and checks nothing. The replace
// in workload.json keeps the last world in __box2d_world; the digest hashes
// the final position (to 1e-3) and angle of every body, in list order.
var __box2d_world;
(function () {
  var inner = __bench;
  __bench = {
    setup: inner.setup,
    run: inner.run,
    check: function (last) {
      inner.check(last);
      var h = 0, n = 0;
      for (var b = __box2d_world.GetBodyList(); b; b = b.GetNext()) {
        var p = b.GetPosition();
        h = (Math.imul(h, 31) + Math.round(p.x * 1000)) | 0;
        h = (Math.imul(h, 31) + Math.round(p.y * 1000)) | 0;
        h = (Math.imul(h, 31) + Math.round(b.GetAngle() * 1000)) | 0;
        n++;
      }
      return 'bodies:' + n + ' hash:' + h;
    }
  };
})();
