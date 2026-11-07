function spreadVarHoisting() {
    if (array !== undefined || object !== undefined || nested !== undefined) throw new Error('var hoisting');
    { var array = [...[22,23]]; var object = {...{x:7}}; var nested = [0, [...[9]]]; }
    if (array.join(',') !== '22,23' || object.x !== 7 || nested[1][0] !== 9) throw new Error('spread values');
}
spreadVarHoisting();
