// Rebuild the isolated Native variant without changing the shipped shader pack.
const fs = require('node:fs'), path = require('node:path'), cp = require('node:child_process');
const assert = require('node:assert/strict');
const root = path.resolve(__dirname, '..');
const name = '940c2635dc1312f4.compute';
const target = path.join(root, 'native/crates/tequila-pc/shaders/skin');
const scratch = fs.mkdtempSync(path.join(require('node:os').tmpdir(), 'cuba-skin-'));
const source = fs.readFileSync(path.join(root, 'shaders/replace', name + '.hlsl'), 'utf8');
const body = fs.readFileSync(path.join(target, 'skin.hlsli'), 'utf8').trimEnd();
const flags = ['-nologo', '-T', 'cs_6_6', '-E', 'main', '-HV', '2021', '-O3', '-Qstrip_reflect', '-WX'];
function compile(label, hlsl) {
    const file = path.join(scratch, label);
    fs.writeFileSync(file + '.hlsl', hlsl, {flag: 'wx'});
    cp.execFileSync(process.env.DXC || 'dxc', [...flags, '-Fo', file + '.dxil', file + '.hlsl'],
        {stdio: 'inherit', windowsHide: true});
    return fs.readFileSync(file + '.dxil');
}
function replaceOne(s, old, updated) {
    assert.equal(s.split(old).length, 2, 'Expected exactly one occurrence of ' + old);
    return s.replace(old, () => updated);
}
const anchor = '                transTint = (0.25f * e * mad(e, e, 3.0f)) * THREE_BY_PI;';
assert.ok(source.includes('if (matId == 19u)'));
assert.ok(source.includes('transBits |= select(val16 > 32767u, 12u, 4u);'));
assert.ok(source.includes('if ((transBits & 4u) != 0u)'));
const shader = replaceOne(source, anchor, anchor + '\n' + body);
const base = compile('original', source);
const variant = compile('skin', shader);
const tag = b => b.subarray(4,20).toString('hex');
assert.equal(tag(base), 'd1921cdef6a70c6847bcc1bd41318b0b', 'Review the source and DXC version before replacing this variant');
assert.notEqual(tag(base), tag(variant));
const file = path.join(target, name + '.dxil');
if (process.argv.includes('--check')) assert.deepEqual(fs.readFileSync(file), variant);
else fs.writeFileSync(file, variant);
console.log(name, base.length, tag(base), '->', variant.length, tag(variant));
for (const n of ['original.hlsl','original.dxil','skin.hlsl','skin.dxil']) fs.unlinkSync(path.join(scratch, n));
fs.rmdirSync(scratch);

// Numerical guard for the transmittance calculation, before multiplying by
// the incoming spectral light. This is not a claim about display luminance.
const luma = ([r,g,b]) => 0.2126 * r + 0.7152 * g + 0.0722 * b;
function model(rgb) {
    const gain = Math.max(0, Math.min(...rgb, 1 - Math.max(...rgb), 0.0625));
    const y = luma(rgb);
    return rgb.map(c => c + gain * (c - y));
}
let changed = 0;
for (let i=0; i<=32; ++i) for (let j=0; j<=32; ++j) for (let k=0; k<=32; ++k) {
    const rgb = [i/32,j/32,k/32], after = model(rgb);
    assert.ok(after.every(c => c >= 0 && c <= 1));
    assert.ok(Math.abs(luma(rgb) - luma(after)) < 1e-12);
    if (i===j && j===k || rgb.includes(0) || rgb.includes(1)) assert.deepEqual(after, rgb);
    if (after.some((c,n) => Math.abs(c-rgb[n]) > 1e-12)) changed++;
}
assert.equal(changed, 31**3 - 31);
console.log('Transmittance model: 35937 valid triples,', changed, 'non-neutral interior triples adjusted');
