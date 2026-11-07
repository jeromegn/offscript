let annexIfDirect = 123;
if (true) function annexIfDirect() {}
if (annexIfDirect !== 123) throw new Error('if declaration overwrote lexical');
let annexIfElse = 234;
if (true) function annexIfElse() {} else function annexIfElse() {}
if (annexIfElse !== 234) throw new Error('if/else declarations overwrote lexical');
let annexElseDirect = 345;
if (false) {} else function annexElseDirect() {}
if (annexElseDirect !== 345) throw new Error('else declaration overwrote lexical');
