/*😀😀😀*/
'use strict';
(function(seed) {
    'use strict';
    var café = seed;
    function résumé(x) { return café + x; }
    if (résumé(2) !== 9) throw new Error('strict Unicode capture');
    if (résumé.toString() !== 'function résumé(x) { return café + x; }') throw new Error('strict source');
})(7);
((arg) => {
    'use strict';
    function éclair(x) { return arg + x; }
    if (éclair(3) !== 11) throw new Error('strict arrow context');
})(8);
print('stream strict Unicode');
