// Framework-like scheduler: tasks queued in batches, flushed by one promise
// reaction per batch (as Vue's nextTick or React's microtask scheduling do),
// with each task awaiting a resolved promise and enqueuing follow-up work.
var N = 20000;
(function () {
  var T0 = Date.now();
  var done = 0, remaining = N;
  var queue = [], flushing = false, resolved = Promise.resolve();
  function flush() {
    flushing = false;
    var jobs = queue; queue = [];
    for (var i = 0; i < jobs.length; i++) jobs[i]();
  }
  function schedule(job) {
    queue.push(job);
    if (!flushing) { flushing = true; resolved.then(flush); }
  }
  async function task() {
    await resolved;
    done++;
    if (--remaining > 0) schedule(task);
    else if (remaining === 0) console.log(done, Date.now() - T0);
  }
  for (var k = 0; k < 10; k++) schedule(task);
})();
