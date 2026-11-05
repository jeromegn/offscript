// Hoisted var declarations must preserve cells shared with mapped arguments.
function arrayAlias(a) {
    var alias = arguments;
    var [a] = [9];
    console.log(a, alias[0]);
    alias[0] = 12;
    console.log(a, alias[0]);
    a = 15;
    console.log(a, alias[0]);
}
arrayAlias(1);
function objectAlias(a) {
    var alias = arguments;
    { var {value: a = 21} = {}; }
    console.log(a, alias[0]);
    alias[0] = 24;
    console.log(a, alias[0]);
}
objectAlias(2);
