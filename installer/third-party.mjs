/**
 * Lists the work of others that is in Alan's installer, with its licenses. In the root of the repository:
 *
 *     node installer/third-party.mjs                    writes THIRD-PARTY.md anew
 *     node installer/third-party.mjs --texts <file>     writes all license texts into one file; build.ps1 puts it into the installer
 *
 * Both fail if a license is none of those below. Needs Rust, and `npm ci` done in app/. Cargo fetches what is not on this PC yet.
 */
import { execFileSync } from 'node:child_process'
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = dirname(dirname(fileURLToPath(import.meta.url)))
const target = 'x86_64-pc-windows-msvc'

/** They ask for no more than keeping their text, and MPL-2.0 for the source of its own files, which is unchanged and public. */
const fine = new Set(['MIT', 'MIT-0', 'Apache-2.0', 'Apache-2.0 WITH LLVM-exception', 'BSD-2-Clause', 'BSD-3-Clause', 'ISC', 'Zlib', '0BSD', 'BSL-1.0',
  'Unlicense', 'CC0-1.0', 'Unicode-3.0', 'CDLA-Permissive-2.0', 'MPL-2.0', 'OFL-1.1'])

/** An SPDX expression: is there a way to use this under licenses that are fine? */
function isFine(expression) {
  const words = expression.replaceAll('/', ' OR ').replaceAll(/([()])/g, ' $1 ').replaceAll(/ WITH /g, '~').trim().split(/\s+/)
  let at = 0
  const one = () => {
    if (words[at] !== '(') return fine.has(words[at++]?.replaceAll('~', ' WITH '))
    at++
    const inside = any()
    at++
    return inside
  }
  const all = () => {
    let good = one()
    while (words[at] === 'AND') { at++; good = one() && good }
    return good
  }
  const any = () => {
    let good = all()
    while (words[at] === 'OR') { at++; good = all() || good }
    return good
  }
  return any() && at === words.length
}

const cargo = (...args) => execFileSync('cargo', args, { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'inherit'] })

// What is linked into the two programs, without tools that only run while they are built.
const tree = cargo('tree', '-p', 'alan-app', '-p', 'alan-service', '-e', 'normal,no-proc-macro', '--target', target, '--prefix', 'none', '--format', '{p}')
const linked = new Set(tree.split('\n').map((line) => /^(\S+) v(\S+)/.exec(line)).filter(Boolean).map(([, name, version]) => `${name} ${version}`))
const metadata = JSON.parse(cargo('metadata', '--format-version', '1', '--filter-platform', target))
const parts = metadata.packages
  .filter((one) => one.source && linked.has(`${one.name} ${one.version}`))
  .map((one) => ({ name: one.name, version: one.version, license: one.license ?? '', from: `https://crates.io/crates/${one.name}`, folder: dirname(one.manifest_path), authors: one.authors }))

const modules = join(root, 'app', 'node_modules')
for (const name of Object.keys(JSON.parse(readFileSync(join(root, 'app', 'package.json'), 'utf8')).dependencies)) {
  const one = JSON.parse(readFileSync(join(modules, name, 'package.json'), 'utf8'))
  parts.push({ name, version: one.version, license: one.license ?? '', from: `https://www.npmjs.com/package/${name}`, folder: join(modules, name), authors: [] })
}
parts.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : a.version < b.version ? -1 : 1))

const bad = parts.filter((one) => !isFine(one.license))
if (bad.length) {
  console.error(`Look at these licenses first:\n${bad.map((one) => `${one.name} ${one.version}: ${one.license || 'none given'}`).join('\n')}`)
  process.exit(1)
}

/** Not known to Cargo or npm. */
const others = [
  ['Wintun', 'the network driver, `wintun.dll`, unchanged and signed by WireGuard LLC', "its makers' [own license for the finished file](https://git.zx2c4.com/wintun/plain/prebuilt-binaries-license.txt)"],
  ['NSIS', 'the program that installs, from Tauri', '[zlib/libpng, and CPL-1.0 with an exception for its LZMA part](https://nsis.sourceforge.io/License)'],
  ['nsis_tauri_utils', 'a helper of that program', '[MIT or Apache-2.0](https://github.com/tauri-apps/nsis-tauri-utils)'],
  ['Microsoft WebView2 loader', 'linked into `Alan.exe`. WebView2 itself is part of Windows and is not in the installer', "[Microsoft's BSD-style license](https://www.nuget.org/packages/Microsoft.Web.WebView2)"],
  ['Rust standard library', 'linked into both programs', '[MIT or Apache-2.0](https://github.com/rust-lang/rust/blob/master/COPYRIGHT)'],
]

const at = process.argv.indexOf('--texts')
if (at < 0) {
  const counts = new Map()
  for (const { license } of parts) counts.set(license, (counts.get(license) ?? 0) + 1)
  const text = `# Work by others in Alan

Everything in the installer that others made. Written by \`node installer/third-party.mjs\`; do not change it by hand. The installer puts the texts of
the licenses beside the program, as \`THIRD-PARTY.txt\`.

| Part | What it is | License |
|---|---|---|
${others.map((row) => `| ${row.join(' | ')} |`).join('\n')}

**Wintun** is not free software. It may be passed on only unchanged, together with a program that uses it through its public interface, and only for
lawful purposes. Whoever builds an installer from this repository gets the file from [its makers](https://www.wintun.net) and accepts that license.

**MPL-2.0** covers a few of the crates below. They are used unchanged, and their source is at the addresses in the table.

## Crates and packages

| Name | Version | License |
|---|---|---|
${parts.map((one) => `| [${one.name}](${one.from}) | ${one.version} | ${one.license} |`).join('\n')}
`
  writeFileSync(join(root, 'THIRD-PARTY.md'), text)
  for (const [license, count] of [...counts].sort((a, b) => b[1] - a[1])) console.log(`${String(count).padStart(4)}  ${license}`)
} else {
  const out = process.argv[at + 1]
  if (!out) throw new Error('--texts needs a file')
  const texts = new Map()
  const without = []
  const add = (file, name) => {
    const text = readFileSync(file, 'utf8').replaceAll('\r\n', '\n').trim()
    if (text) texts.set(text, [...(texts.get(text) ?? []), name])
  }
  for (const one of parts) {
    const name = `${one.name} ${one.version}`
    const files = readdirSync(one.folder).filter((file) => /^(licen[sc]e|copying|notice|copyright|unlicen[sc]e)/i.test(file) && statSync(join(one.folder, file)).isFile())
    for (const file of files) add(join(one.folder, file), name)
    if (!files.length) without.push(`${name}: ${one.license}${one.authors.length ? `, by ${one.authors.join(', ')}` : ''}, ${one.from}`)
  }
  const nsis = join(process.env.LOCALAPPDATA ?? '', 'tauri', 'NSIS-3.13', 'COPYING')
  if (existsSync(nsis)) add(nsis, 'NSIS')
  const plain = (text) => text.replaceAll(/\[([^\]]+)\]\(([^)]+)\)/g, '$1, $2').replaceAll('`', '')
  const line = `\n\n${'-'.repeat(100)}\n`
  writeFileSync(out, `Work by others in Alan, and its licenses\n\n${others.map(([name, what, license]) => `${name}: ${plain(what)}. ${plain(license)}`).join('\n')}

These come without a text of their own; the usual text of the license named here applies:
${without.join('\n')}${[...texts].map(([text, names]) => `${line}${[...new Set(names)].join(', ')}\n\n${text}`).join('')}\n`)
  console.log(`${texts.size} texts of ${parts.length} parts, ${without.length} parts without one`)
}
