// Rebuild the isolated Native variant without changing the shipped shader pack.
const fs = require('node:fs'), path = require('node:path'), cp = require('node:child_process');
const assert = require('node:assert/strict');
const root = path.resolve(__dirname, '..');
const name = 'f0c91b4d2578f5bf.compute';
const target = path.join(root, 'native/crates/tequila-pc/shaders/paint');
const scratch = fs.mkdtempSync(path.join(require('node:os').tmpdir(), 'cuba-paint-'));
const source = fs.readFileSync(path.join(root, 'shaders/replace', name + '.hlsl'), 'utf8');
const body = fs.readFileSync(path.join(target, 'paint.hlsli'), 'utf8').trimEnd();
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
let shader = replaceOne(source, 'float specRoughAdj, float roughCurve, float4 rtCurve)',
    'float specRoughAdj, float roughCurve, float4 rtCurve, bool paint)');
shader = replaceOne(shader, '    float ign = eval_ign(pCenter, (float)((frameIdx5504 & 7u) + 4u));', body);
shader = replaceOne(shader, 'specRoughAdj, roughCurve, rtCurve);',
    'specRoughAdj, roughCurve, rtCurve,\n                (flags & (8192u | 65536u)) == 8192u && lobe0 == 0u && wetEff == 0.0f && wetRaw_out == 0.0f);');
const base = compile('original', source);
const variant = compile('paint', shader);
const tag = b => b.subarray(4,20).toString('hex');
assert.equal(tag(base), 'dabb90cbf211eefc6de3496eac0668fb', 'Review the source and DXC version before replacing this variant');
assert.notEqual(tag(base), tag(variant));
const file = path.join(target, name + '.dxil');
if (process.argv.includes('--check')) assert.deepEqual(fs.readFileSync(file), variant);
else fs.writeFileSync(file, variant);
console.log(name, base.length, tag(base), '->', variant.length, tag(variant));
for (const n of ['original.hlsl','original.dxil','paint.hlsl','paint.dxil']) fs.unlinkSync(path.join(scratch, n));
fs.rmdirSync(scratch);
