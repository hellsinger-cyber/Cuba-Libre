// Run from the checkout with the x64 Windows SDK fxc on PATH or in FXC.
// Rebuild just the two PSOs used by the UQ profile. No game files involved.
const fs = require('node:fs'), path = require('node:path'), cp = require('node:child_process');
const cwd = path.join(__dirname, '../native/crates/tequila-pc/shaders');
const compiler = process.argv[2] || process.env.FXC || 'fxc.exe';
const args = ['/nologo','/WX','/T','cs_5_1','/E','main'];
for (const name of ['SHARPEN_HDR','SHARPEN_RCAS_TILE','TEQUILA_R5_PEAKS','TEQUILA_R16_LIGHT','TEQUILA_R17_WIDE','CUBA_DAYLIGHT_EDGES','CUBA_CLARITY','CUBA_DETAIL_20']) {
    args.push('/D', name + '=1');
}
args.push('/D', 'SHARPEN_CAS=0');
for (const variant of ['day','rain']) {
    const file = 'rcas_hdr_' + variant + '20.dxbc';
    const extra = variant === 'rain' ? ['/D','CUBA_RAIN_FIDELITY=1'] : [];
    cp.execFileSync(compiler, [...args,...extra,'/Fo',file,'sharpen.hlsl'], {cwd,windowsHide:true,stdio:'inherit'});
    const code = fs.readFileSync(path.join(cwd,file));
    if (code.toString('ascii',0,4) !== 'DXBC') throw Error('bad shader: '+file);
    console.log(file,code.length);
}
