// Mixed prefixes must retain UTF-16 ordering and exact surrogate code units.
(function() {
    var keys = ['', '\x00', 'a', 'aa', 'ab', 'abcdefghijklmnopqrstuvwxyz-long-name',
        'abcdefghijklmnopqrstuvwxyz-long-name-a', '\x7f', '\x80', 'café',
        '\u0100', '\ud7ff', '\ud800', '\ud800\udc00', '😀', '\udfff', '\ue000', '\uffff'];
    var object = Object.create(null);
    for (var i = 0; i < keys.length; i++) object[keys[i]] = i + 1;
    for (var j = 0; j < keys.length; j++) {
        if (object[keys[j]] !== j + 1) throw new Error('mixed prefix lookup ' + j);
        var descriptor = Object.getOwnPropertyDescriptor(object, keys[j]);
        if (!descriptor.enumerable || !descriptor.writable || !descriptor.configurable)
            throw new Error('mixed prefix descriptor ' + j);
    }
    if (Object.keys(object).join('|') !== keys.join('|')) throw new Error('mixed prefix enumeration');
    if (object['caf\u00e9'] !== 10 || object['\u{1f600}'] !== 15) throw new Error('escaped spelling identity');
    var literal = {before: 1, 'é': 2, after: 3, '😀': 4, '\ud800': 5, '\ue000': 6, '\udfff': 7};
    if (Object.keys(literal).join('|') !== 'before|é|after|😀|\ud800|\ue000|\udfff')
        throw new Error('literal mixed prefix order');
    var café = 19;
    function read() { return café + literal['é'] + object['abcdefghijklmnopqrstuvwxyz-long-name']; }
    if (read() !== 27) throw new Error('mixed prefix capture');
    café = 23;
    literal['\u00e9'] = 8;
    if (read() !== 37 || literal['é'] !== 8) throw new Error('mixed prefix mutation');
    delete object['😀'];
    object['\ud83d\ude00'] = 43;
    if (object['😀'] !== 43 || Object.keys(object)[keys.length - 1] !== '😀')
        throw new Error('mixed prefix reinsertion');
    print('stream mixed names');
})();
