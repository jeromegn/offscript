var directRetentionSize = 1;
function directRetention(p) {
    var values = new Array(directRetentionSize);
    for (var i = 0; i < values.length; i++) values[i] = i;
    return eval('p');
}
for (var i = 0; i < 3; i++) {
    if (directRetention(i) !== i) throw Error('retained caller result');
}
print('tier0 direct eval retention ok');
