// console.log and print stage their text in the scratch area in bounded
// batches (fs_write_values): a 70,000-character string trapped with an
// out-of-bounds store. src/units.rs console_output_of_any_length checks the
// text itself.
console.log("x".repeat(70000));
console.log("é".repeat(30000), "中".repeat(40000));
console.log("😀".repeat(20000));
var many = [];
for (var i = 0; i < 3000; i++) many.push(i);
console.log(...many);
print("p".repeat(100000));
