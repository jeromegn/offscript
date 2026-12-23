// node bench/arguments-census.cjs FIXTURE_DIR OUTPUT_DIR
// Generate separate counted .src/.driver/.check inputs for bench/probes/interp_props.rs.
const fs = require('node:fs');
const path = require('node:path');

function loadParser(name, bundled) {
    try { return require(name); } catch (error) {
        if (error.code !== 'MODULE_NOT_FOUND') throw error;
        // Node 24 and 26 also ship Acorn with the debugger.
        const module = { exports: {} };
        const source = process.binding('natives')[bundled];
        if (!source) throw error;
        new Function('exports', 'module', source)(module.exports, module);
        return module.exports;
    }
}

const acorn = loadParser('acorn', 'internal/deps/acorn/acorn/dist/acorn');
const walk = loadParser('acorn-walk', 'internal/deps/acorn/acorn-walk/dist/walk');
const [input, output] = process.argv.slice(2);
const counter = '__fsArgumentReadCounter_8';
fs.mkdirSync(output, { recursive: true });

function instrument(source, jqueryPayload) {
    const tree = acorn.parse(source, { ecmaVersion: 'latest', allowReturnOutsideFunction: true });
    const edits = [];
    let sites = 0;
    walk.fullAncestor(tree, (node, _, ancestors, kind) => {
        if (jqueryPayload && node.type === 'VariableDeclarator' && node.id.name === 'JQUERY_JS') {
            // CodeLoad appends its driver to this library and executes it by indirect eval.
            const library = instrument(node.init.value, false);
            edits.push([node.init.start, node.init.end, JSON.stringify(library.source)]);
            sites += library.sites;
            return;
        }
        if (node.type !== 'Identifier' || node.name !== 'arguments' ||
            kind === 'VariablePattern' || kind === 'Pattern') return;
        const parent = ancestors.at(-2);
        const owner = ancestors.findLast(n => n.type === 'FunctionDeclaration' || n.type === 'FunctionExpression');
        if (!owner || owner.params.some(p => p.name === 'arguments')) return;
        if ((parent.type === 'AssignmentExpression' && parent.left === node) || parent.type === 'UpdateExpression') return;
        const key = parent.type === 'Property' && parent.shorthand ? 'arguments:' : '';
        edits.push([node.start, node.end, key + '(++' + counter + ',arguments)']);
        sites++;
    });
    for (const [start, end, replacement] of edits.sort((a,b) => b[0] - a[0])) {
        source = source.slice(0,start) + replacement + source.slice(end);
    }
    return { source, sites };
}

for (const file of fs.readdirSync(input).filter(s => s.endsWith('.src')).sort()) {
    const row = path.basename(file, '.src');
    const original = fs.readFileSync(path.join(input, file), 'utf8');
    const { source, sites } = instrument(original, /^jquery(?:-|$)/.test(row));
    const driver = fs.readFileSync(path.join(input, row + '.driver'), 'utf8');
    fs.writeFileSync(path.join(output, file), source + '\nvar ' + counter + ';');
    fs.writeFileSync(path.join(output, row + '.driver'), counter + '=0;' + driver);
    fs.writeFileSync(path.join(output, row + '.check'), 'console.log("reads,' + row + '," + ' + counter + ')');
    console.log(row + ',' + sites);
}
