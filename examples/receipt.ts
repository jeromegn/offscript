type Item = { name: string; quantity: number; cents: number };

function receipt(items: Item[]): string {
    const lines = items.map(item => `${item.quantity} × ${item.name}`);
    const total = items.reduce((sum, item) => sum + item.quantity * item.cents, 0);
    lines.push(`Total: $${(total / 100).toFixed(2)}`);
    return lines.join("\n");
}

console.log(receipt([
    { name: "Coffee", quantity: 2, cents: 350 },
    { name: "Muffin", quantity: 1, cents: 275 },
]));
