// Top-level execution is the measurement; check() reports what the script defined.
var __bench = {
  run: function () { return 0; },
  check: function () { return [typeof ytcfg, typeof yt, typeof ytplayer, typeof ytInitialData].join(','); }
};
