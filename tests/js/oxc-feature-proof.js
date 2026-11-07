function dependent(values) {
    var i;
    i = 0;
    var j = i + 1;
    j += 1;
    return values[j];
}
function caughtKey() {
    try { throw 'ma' + 'tch'; } catch (key) {
        var result = 'abc'[key]('b');
        var key = 0;
        return result[0];
    }
}
if (dependent([3, 5, 7]) !== 7 || caughtKey() !== 'b') throw new Error('feature proof');
print('ok');
