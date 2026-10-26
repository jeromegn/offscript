// Passing the whole leaf to console.log keeps it generic from creation.
const leaf = { value: 7 };

// The parent stays native: it holds a reference to the same generic leaf.
const parent = { leaf: leaf, label: "value=" };
const other = { value: 5 };
const alias = parent.leaf;

console.log(alias);
console.log(parent.label + (parent.leaf.value + other.value));
