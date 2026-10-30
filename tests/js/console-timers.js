// console.time, timeLog and timeEnd print "<label>: <ms> ms" (variable, so
// this has no expected output); timeEnd forgets the timer.
console.time();
console.timeLog(undefined, "extra");
console.timeEnd();
console.timeEnd();
console.time("named");
console.timeEnd("named");
