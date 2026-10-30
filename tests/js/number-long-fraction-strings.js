// Number(`${hours}.${fraction}`) as built by
// built-ins/Temporal/Duration/prototype/total/precision-exact-mathematical-values-6.js:
// a 22-digit fraction after the integer hours, with trailing zeros. The expected
// bit patterns are the binary64 values of the exact decimal texts. The old
// repeated-multiplication conversion missed these by about 1e-9.
var f = new Float64Array(1);
var u = new Uint32Array(f.buffer);
function hex(x) {
  f[0] = x;
  return (u[1] >>> 0).toString(16).padStart(8, '0') + (u[0] >>> 0).toString(16).padStart(8, '0');
}
var cases = [
  ['816.5692187493500000000000', '4089848dc28f45d3'],
  ['7825.5182402891027777777777', '40be9184ab65452b'],
  ['0.2915446066761111111111', '3fd2a8aab5bff0ef'],
  ['2055144.6950217901030555555555', '413f5be8b1ecf2b3'],
  ['31.2807596552069444444444', '403f47dfdd61266a'],
  ['24.8219443223297222222222', '4038d26af16f89fe'],
  ['17746.8358593073080555555555', '40d154b57eb8093c'],
  ['3954.1587910493383333333333', '40aee4514d0f779d'],
  ['258054064.7728921920061111111111', '41aec32f618bb886'],
  ['5469.0002470013755555555555', '40b55d00102ffed4'],
  ['7870.0001889007694444444444', '40bebe000c613aa0'],
  ['0.0002197174041666666666', '3f2ccc7e21697a01']
];
for (var i = 0; i < cases.length; i++) {
  var got = hex(Number(cases[i][0]));
  if (got !== cases[i][1]) throw new Error('case ' + i + ' ' + cases[i][0] + ' bits ' + got + ' expected ' + cases[i][1]);
}
