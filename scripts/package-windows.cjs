// Package a new directory from compiled files and pinned libraries. Never copy a player install.
'use strict'
const fs = require('node:fs')
const p = require('node:path')
const { createHash } = require('node:crypto')
const assert = require('node:assert/strict')
const zlib = require('node:zlib')
const root = p.resolve(__dirname, '..')
const [work, runtimes, target, buildId] = process.argv.slice(2)
assert(work && runtimes && target && /^[a-f0-9]{12}-[0-9]{14}$/i.test(buildId), 'Expected build directory, runtime directory, fresh output and build ID')
const sha = bytes => createHash('sha256').update(bytes).digest('hex')
const files = new Map()
const put = (name, from, expected) => {
  assert(!files.has(name), name)
  assert(fs.lstatSync(from).isFile(), from)
  const data = fs.readFileSync(from)
  if (expected) assert.equal(sha(data), expected, name)
  files.set(name, { from, hash: sha(data) })
  return data
}
const rel = 'x86_64-pc-windows-msvc/release'
const host = p.join(work, 'build/host', rel)
const native = p.join(work, 'build/native', rel)
const bins = {
  'Cuba Libre.exe': p.join(work, 'build/launcher/release/tequila-launcher.exe'),
  'Play/tequila.exe': p.join(host, 'tequila.exe'),
  'Play/native/tequila-native.exe': p.join(native, 'tequila-native.exe'),
  'Play/native/tequila_native.dll': p.join(native, 'tequila_native.dll')
}
for (const [name, path] of Object.entries(bins)) {
  const b = put(name, path)
  assert.equal(b.toString('ascii', 0, 2), 'MZ')
  const pe = b.readUInt32LE(60)
  assert.equal(b.readUInt32LE(pe), 0x4550)
  assert.equal(b.readUInt16LE(pe + 4), 0x8664)
  if (!name.includes('/native/')) assert(b.includes('TEQUILA-BUILD-ID:' + buildId + ';'), name)
  if (name.endsWith('.dll')) assert(b.includes(buildId), name)
  for (const dir of [root, p.resolve(work), process.env.USERPROFILE].filter(Boolean)) {
    for (const s of [dir, dir.replaceAll('\\', '/')]) {
      for (const enc of ['utf8', 'utf16le']) assert(!b.includes(Buffer.from(s, enc)), 'Local path in ' + name)
    }
  }
}
const launcher = fs.readFileSync(bins['Cuba Libre.exe'])
const assets = fs.readdirSync(p.join(root, 'launcher/dist/assets')).filter(n => /^(index-|malecon-|isla-|cuba-libre-)/.test(n))
assert(assets.some(n => n.endsWith('.js')) && assets.some(n => n.endsWith('.css')))
for (const asset of assets) assert(launcher.includes(asset), 'Stale embedded asset ' + asset)
const core = fs.readFileSync(bins['Play/tequila.exe'])
const out = fs.readdirSync(p.join(host, 'build')).map(n => p.join(host, 'build', n, 'out'))
  .filter(d => fs.existsSync(p.join(d, 'bundled_native.rs')) && fs.existsSync(p.join(d, 'tequila_native.dll.z')))
  .find(d => core.includes(fs.readFileSync(p.join(d, 'tequila_native.dll.z'))))
assert(out, 'No matching bundled Native build')
assert(!fs.existsSync(p.join(out, 'reference.dll.z')), 'Unexpected comparison DLL')
assert(fs.readFileSync(p.join(out, 'bundled_native.rs'), 'utf8').includes('REFERENCE: Option<Part> = None;'), 'Comparison mode must be off')
for (const n of ['tequila_native.dll', 'tequila-native.exe', 'D3D12Core.dll', 'render.pipelines']) {
  const zipped = fs.readFileSync(p.join(out, n + '.z'))
  assert(core.includes(zipped), 'Missing embedded ' + n)
  const b = zlib.inflateRawSync(zipped)
  if (n === 'render.pipelines') {
    assert.equal(b.toString('ascii', 0, 8), 'VICPSOS1')
    assert(b.length >= fs.statSync(p.join(work, 'carry.pipelines')).size)
  } else {
    const expected = n === 'D3D12Core.dll' ? p.join(runtimes, 'D3D12', n) : p.join(native, n)
    assert(b.equals(fs.readFileSync(expected)), 'Embedded version mismatch for ' + n)
  }
}
const pins = require('../packaging/runtimes.json')
for (const [name, hash] of Object.entries(pins)) put('Play/' + name, p.join(runtimes, name), hash)
put('Play/native/D3D12/D3D12Core.dll', p.join(runtimes, 'D3D12/D3D12Core.dll'), pins['D3D12/D3D12Core.dll'])
// HF6 can also be packaged without Fast-Stream. If supplied, the x64
// DirectStorage runtime and its accompanying notices must match the pinned set.
const ds = p.join(runtimes, 'native', 'DirectStorage')
if (fs.existsSync(ds)) {
  for (const [name, hash] of Object.entries(require('../packaging/directstorage.json'))) {
    put('Play/native/DirectStorage/' + name, p.join(ds, name), hash)
  }
}
for (const name of ['RELEASE-NOTES.md', 'docs/cuba-libre/major-update.png', 'docs/cuba-libre/save-manager.png',
  'docs/cuba-libre/hf6-validation.md', 'docs/cuba-libre/hf6/first-light.png', 'docs/cuba-libre/hf4-validation.md', 'docs/cuba-libre/hf3-validation.md', 'docs/cuba-libre/v3.1.0-validation.md',
  'native/crates/tequila-pc/shaders/vipt/README.md']) {
  put(name, p.join(root, name))
}
// Native uses the local render.pack. Build-time Classic replacements stay out of both packages.
for (const name of ['README.md', 'INSTALL.md', 'BUILD.md', 'LICENSE', 'ATTRIBUTION.md', 'CHANGELOG.md',
  'THIRD-PARTY-NOTICES.md', 'docs/cuba-libre/cover.png', 'docs/cuba-libre/garage.png', 'docs/cuba-libre/quick-settings.png',
  'docs/cuba-libre/setup.png', 'docs/cuba-libre/home.png', 'docs/cuba-libre/intro.png']) {
  put(name, p.join(root, name))
}
for (const [name, path] of Object.entries(require('../packaging/notices.json'))) put('Play/licenses/' + name, p.join(root, path))
assert(!fs.existsSync(target), 'Choose a new output directory')
fs.mkdirSync(target, { recursive: false })
let sums = ''
for (const name of Array.from(files.keys()).sort()) {
  const { from, hash } = files.get(name)
  const dest = p.join(target, name)
  fs.mkdirSync(p.dirname(dest), { recursive: true })
  fs.copyFileSync(from, dest, fs.constants.COPYFILE_EXCL)
  assert.equal(sha(fs.readFileSync(dest)), hash)
  sums += hash + '  ' + name + '\n'
}
fs.writeFileSync(p.join(target, 'FILES.sha256'), sums)
console.log('Packaged ' + files.size + ' verified files for Native.')
