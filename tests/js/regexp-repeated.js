// Repeated short inputs can share matcher work, never the returned objects.
function check(x) {
    if (!x) throw Error("repeated RegExp result");
}
const re = /(?<p>ab)(C)?(d)/di;
const sticky = /(?<p>ab)(C)?(d)/diy;
const many = /(?<p>ab)(C)?(d)/dig;
const repeat = /([ab]+)/g;
let calls = 0;
for (let i = 0; i < 36; ++i) {
    const s = String.fromCharCode(58, 65, 98, 100);
    for (let j = 0; j < 3; j++) {
        check(re.test(s));
        const m = re.exec(s);
        check(m.index === 1 && m.input === s && m[1] === 'Ab' && m.groups.p === 'Ab');
        check(m[2] === undefined && m.indices[2] === undefined && m[3] === 'd');
        check(m.indices.groups.p === m.indices[1] && m.indices[1][0] === 1 && m.indices[3][1] === 4);
        m[3] = 'x';
        m.groups.p = 'Q';
        m.indices[1][0] = 89;
    }
    check(!sticky.test(s) && sticky.lastIndex === 0);
    sticky.lastIndex = 1;
    check(sticky.exec(s).index === 1 && sticky.lastIndex === 4);
    check(s.replace(many, '<$<p>:$2$3>') === ':<Ab:d>');
    check(s.replace(many, (x,p,q,r,at,original,groups) => {
        calls++;
        check(x === 'Abd' && p === 'Ab' && q === undefined && r === 'd');
        check(at === 1 && original === s && groups.p === 'Ab');
        return 'k' + new RegExp('(.)(.)').exec('ok')[1];
    }) === ':ko');
    check(many.lastIndex === 0);
    for (const t of ['a','ab','abab','a-b','a-b','ac','ac','x','x','a','a']) {
        check(t.replace(repeat, 'x') === t.split('c').map(v =>
           v.split('-').map(u => u.length ? 'x' : '').join('-')).join('c'));
    }
    check(!re.test('zz') && !re.test('zz') && re.test(s) && re.test(s));
    check(!re.test(':Abe'));
    check(!re.test('ab\u{10064}'));
}
check(calls === 36);
let n = 0;
re.lastIndex = {valueOf() { n++;return 100; }};
check(re.exec('Abd')[1] === 'Ab' && re.test('Abd') && n === 2);
// Revisit the same program after unrelated and changing inputs. Include
// enough programs to evict prior entries even with a full table.
const compiled = [];
for (let i = 0; i < 160; i++) compiled.push(new RegExp("^q" + i + "-(.*)$", "d"));
for (let i = 0; i < 400; i++) {
    const index = i % 2 === 0 ? 1 : 65;
    const pattern = compiled[index];
    const value = "q" + index + "-" + i;
    check(pattern.test(value));
    check(!pattern.test("bad" + i));
    check(pattern.exec(value)[1] === String(i));
}
for (let i = 0; i < 100; i++) {
    const m = compiled[1].exec("q1-end");
    check(m[1] === "end" && m.indices[1][0] === 3);
}
console.log('ok');
