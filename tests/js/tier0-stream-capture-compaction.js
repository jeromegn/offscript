var streamCaptureRoot = 3;
(function(seed) {
    var closures = [];
    var later;
    closures.push(function() { return streamCaptureRoot + seed + later; });
    closures.push(function() { return seed + later + streamCaptureRoot; });
    {
        let seed = 11;
        closures.push(function() { return seed + later + streamCaptureRoot; });
        closures.push(() => () => seed + later + streamCaptureRoot);
    }
    var siblings = function(seed) {
        var later = 17;
        return [function() { return seed + later + streamCaptureRoot; },
            () => () => seed + later + streamCaptureRoot];
    };
    var pair = siblings(13);
    closures.push(function() { return streamCaptureRoot + seed + later; });
    closures.push(function() { return seed + later + streamCaptureRoot; });
    function first() { return seed + streamCaptureRoot + later; }
    function second() { return first() + seed + streamCaptureRoot + later; }
    later = 7;
    streamCaptureRoot = 5;
    if (closures[0]() !== 14 || closures[1]() !== 14 || closures[2]() !== 23
        || closures[3]()() !== 23 || closures[4]() !== 14 || closures[5]() !== 14
        || pair[0]() !== 35 || pair[1]()() !== 35 || first() !== 14 || second() !== 28)
        throw new Error('stream capture compaction');
    later = 19;
    if (closures[0]() !== 26 || closures[2]() !== 35 || pair[0]() !== 35 || second() !== 52)
        throw new Error('stream capture mutation');
})(2);
(function() {
    var shared = 23;
    var left = function() { return shared + streamCaptureRoot; };
    var right = () => shared + streamCaptureRoot;
    if (left() !== 28 || right() !== 28) throw new Error('stream sibling context');
})();
print('stream capture compaction ok');
