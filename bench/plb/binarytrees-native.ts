// PLB binarytrees/1.ts, syntax/type adaptation only. No engine fallback.
// The harness replaces Deno.args[0], just as for the upstream source.
class TreeNode {
    left: TreeNode | null;
    right: TreeNode | null;
    constructor(left: TreeNode | null, right: TreeNode | null) {
        this.left = left;
        this.right = right;
    }
}

function main(): void {
    const input = +Deno.args[0];
    const maxDepth = input > 6 ? input : 6;
    const stretchDepth = maxDepth + 1;
    const stretchTree = createTree(stretchDepth);
    console.log("stretch tree of depth " + stretchDepth + "\t check: " + checksum(stretchTree));
    const longLivedTree = createTree(maxDepth);
    for (let depth = 4; depth <= maxDepth; depth += 2) {
        const iterations = 1 << (maxDepth - depth + 4);
        let sum = 0;
        for (let i = 0; i < iterations; i += 1) {
            const tree = createTree(depth);
            sum += checksum(tree);
        }
        console.log(iterations + "\t trees of depth " + depth + "\t check: " + sum);
    }
    console.log("long lived tree of depth " + maxDepth + "\t check: " + checksum(longLivedTree));
}

function checksum(node: TreeNode): number {
    const left = node.left;
    const right = node.right;
    if (left === null) {
        return 1;
    }
    if (right === null) {
        return 1;
    }
    return 1 + checksum(left) + checksum(right);
}

function createTree(depth: number): TreeNode {
    if (depth > 0) {
        depth = depth - 1;
        return new TreeNode(createTree(depth), createTree(depth));
    }
    return new TreeNode(null, null);
}

main();
