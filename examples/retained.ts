type Point = { readonly x: number; readonly y: number };

function makePoint(x: number, y: number): Point {
    return { x: x, y: y };
}

function weight(point: Point): number {
    return point.x * 2 + point.y;
}

function sum(points: readonly Point[]): number {
    let total = 0;
    for (const point of points) {
        total += weight(point);
    }
    return total;
}

// Retain every record, pass the collection across function boundaries, then
// revisit the same records in a second traversal. Result: 3*n*n - n for n >= 0
// integral, so 2,999,000 at 1,000 records and 299,990,000 at 10,000 records.
function workload(iterations: number): number {
    const points: Point[] = [];
    for (let i = 0; i < iterations; i++) {
        points.push(makePoint(i, i + 1));
    }
    const alias = points;
    return sum(points) + sum(alias);
}

console.log("retained: " + workload(10));
