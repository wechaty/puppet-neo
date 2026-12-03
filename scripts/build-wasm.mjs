// Build Neo's WebAssembly session and its Node bindings into wasm/pkg.
import { mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { execFileSync, spawnSync } from 'node:child_process'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url))
const target = 'wasm32-unknown-unknown'
const manifest = ['--manifest-path', 'wasm/Cargo.toml']

function run(command, args) {
  const { status, error } = spawnSync(command, args, { cwd: root, stdio: 'inherit' })
  if (error) throw error
  if (status !== 0) process.exit(status ?? 1)
}

const metadata = JSON.parse(execFileSync('cargo', [
  'metadata', '--locked', '--format-version', '1', ...manifest, '--filter-platform', target,
], { cwd: root, encoding: 'utf8' }))

// wasm-bindgen's command-line tool must match the crate version in Cargo.lock.
const bindgen = metadata.packages.find(pkg => pkg.name === 'wasm-bindgen' && pkg.source)
const tool = spawnSync('wasm-bindgen', ['--version'], { encoding: 'utf8' })
if (tool.error || !tool.stdout.includes(bindgen.version)) {
  throw new Error(`Install wasm-bindgen ${bindgen.version}: cargo install --locked wasm-bindgen-cli --version ${bindgen.version}`)
}

run('cargo', ['build', '--release', '--locked', ...manifest, '--target', target])
const output = join(root, 'wasm', 'pkg')
rmSync(output, { recursive: true, force: true })
run('wasm-bindgen', [
  '--target', 'experimental-nodejs-module', '--out-dir', output, '--out-name', 'neo',
  join(root, 'wasm', 'target', target, 'release', 'puppet_neo_wasm.wasm'),
])

const notices = metadata.packages
  .filter(pkg => pkg.source)
  .sort((a, b) => a.name.localeCompare(b.name))
  .map(pkg => {
    const directory = dirname(pkg.manifest_path)
    const paths = new Set(readdirSync(directory, { withFileTypes: true })
      .filter(entry => entry.isFile() && /^(license|licence|notice|copying|copyright|unlicense)([._-].*)?$/i.test(entry.name))
      .map(entry => entry.name))
    if (pkg.license_file) paths.add(pkg.license_file)
    return [`${pkg.name} ${pkg.version} (${pkg.license ?? 'see license text'})`, pkg.repository,
      ...[...paths].sort().map(path => readFileSync(join(directory, path), 'utf8'))].filter(Boolean).join('\n\n')
  })
mkdirSync(output, { recursive: true })
writeFileSync(join(output, 'THIRD-PARTY.txt'), `${notices.join('\n\n---\n\n')}\n`)
