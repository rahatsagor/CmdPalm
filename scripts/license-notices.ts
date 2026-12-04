// Run on Bun after the Rust and web dependencies have been fetched. Collect
// upstream notice files from the resolved versions, including vendored crypto.
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const separator = '\n\n' + '='.repeat(78) + '\n\n'

function command(args: string[], cwd = root): string {
  const result = Bun.spawnSync(args, { cwd, stdout: 'pipe', stderr: 'pipe', maxBuffer: 64 * 1024 * 1024 })
  if (result.exitCode !== 0) throw new Error(`${args.join(' ')} failed: ${result.stderr.toString().trim()}`)
  return result.stdout.toString()
}

// Scan nested vendored code too: AWS-LC carries several upstream
// notices beyond their top-level license. Never follow symlinks.
function noticeFiles(dir: string, licenseDirectory = false): string[] {
  const files: string[] = []
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory() && !['.git', 'target', 'node_modules'].includes(entry.name)) files.push(...noticeFiles(join(dir, entry.name), licenseDirectory || /^licen[cs]es?$/i.test(entry.name)))
    else if (entry.isFile() && (licenseDirectory || /^(?:unlicen[cs]e|licen[cs]e|copying|copyright|notice)(?:[._-]|$)/i.test(entry.name))) files.push(join(dir, entry.name))
  }
  return files.sort()
}

export interface LicenseText {
  file: string
  text: string
}

export interface PackageSection {
  header: string
  texts: LicenseText[]
  provenance?: string
}

function notices(name: string, version: string, license: string | null, dir: string, extra?: string | null): PackageSection {
  const files = new Set(noticeFiles(dir))
  if (extra) files.add(resolve(dir, extra))
  let provenance: string | undefined
  // Some workspace crates omit the repository's license in their published
  // tarball. These fallbacks are copied from that crate's exact VCS commit.
  if (!files.size) {
    const fallback = join(root, 'packaging/licenses/rust', `${name}-${version}`)
    if (existsSync(fallback)) {
      provenance = readFileSync(join(fallback, 'SOURCES.json'), 'utf8').trim()
      const sources = JSON.parse(provenance) as { name: string; version: string; files: { file: string; sha256: string }[] }
      if (sources.name !== name || sources.version !== version) throw new Error(`Wrong fallback license version for ${name}`)
      for (const source of sources.files) {
        const file = join(fallback, source.file)
        if (createHash('sha256').update(readFileSync(file)).digest('hex') !== source.sha256) throw new Error(`Changed upstream notice: ${file}`)
        files.add(file)
      }
      dir = fallback
    }
  }
  if (!files.size) throw new Error(`No upstream license text found for ${name} ${version}. Add a versioned notice before shipping.`)
  const seen = new Set<string>()
  const texts: LicenseText[] = []
  for (const file of [...files].sort()) {
    const text = readFileSync(file, 'utf8').trim()
    if (!text || seen.has(text)) continue
    seen.add(text)
    texts.push({ file: relative(dir, file), text })
  }
  if (!texts.length) throw new Error(`Empty upstream licenses for ${name} ${version}`)
  return { header: `${name} ${version}\nLicense: ${license ?? 'See upstream text'}\n`, texts, ...(provenance ? { provenance } : {}) }
}

interface CargoPackage { id: string; name: string; version: string; authors: string[]; license: string | null; license_file: string | null; manifest_path: string }
interface Metadata {
  packages: CargoPackage[]
  workspace_members: string[]
  resolve: { nodes: { id: string; deps: { pkg: string; dep_kinds: { kind: string | null }[] }[] }[] }
}

function rustNotices(): PackageSection[] {
  const metadata = JSON.parse(command(['cargo', 'metadata', '--locked', '--offline', '--format-version', '1', '--filter-platform', 'aarch64-apple-darwin'])) as Metadata
  const core = metadata.packages.find((pkg) => pkg.name === 'cmdpalm-core')
  if (!core) throw new Error('Missing cmdpalm-core metadata')
  const nodes = new Map(metadata.resolve.nodes.map((node) => [node.id, node]))
  const included = new Set<string>()
  const visit = (id: string) => {
    if (included.has(id)) return
    included.add(id)
    const node = nodes.get(id)
    if (!node) throw new Error(`Missing resolved dependency: ${id}`)
    for (const dep of node.deps) if (dep.dep_kinds.some((kind) => kind.kind !== 'dev')) visit(dep.pkg)
  }
  visit(core.id)
  return metadata.packages.filter((pkg) => included.has(pkg.id) && !metadata.workspace_members.includes(pkg.id))
    .sort((a, b) => `${a.name}@${a.version}`.localeCompare(`${b.name}@${b.version}`, 'en'))
    .map((pkg) => {
      const section = notices(pkg.name, pkg.version, pkg.license, dirname(pkg.manifest_path), pkg.license_file)
      return {
        ...section,
        header: `Source: https://crates.io/crates/${pkg.name}/${pkg.version}\nAuthors listed by upstream: ${pkg.authors.join(', ')}\n\n${section.header}`,
      }
    })
}

interface BunLicense { name: string; versions: string[]; paths: string[]; license: string }
function webNotices(): PackageSection[] {
  const licenses = JSON.parse(command(['bun', 'pm', 'licenses', '--prod', '--json'], join(root, 'web'))) as Record<string, BunLicense[]>
  const packages = Object.values(licenses).flat().map((pkg) => ({ name: pkg.name, path: pkg.paths[0]! }))
  // Tailwind's preflight CSS and Vite's preload helper are emitted into the
  // client even though their packages are development dependencies.
  for (const name of ['tailwindcss', 'vite']) packages.push({ name, path: join(root, 'web/node_modules', name) })
  return packages.sort((a, b) => a.name.localeCompare(b.name, 'en')).map((pkg) => {
    const manifest = JSON.parse(readFileSync(join(pkg.path, 'package.json'), 'utf8')) as { name: string; version: string; license: string }
    const section = notices(manifest.name, manifest.version, manifest.license, pkg.path)
    return { ...section, header: `Source: https://www.npmjs.com/package/${manifest.name}/v/${manifest.version}\n\n${section.header}` }
  })
}

function sparkleNotices(): string {
  const project = readFileSync(join(root, 'apple/project.yml'), 'utf8')
  const version = project.match(/Sparkle:\s*\n\s+url:[^\n]*\n\s+exactVersion:\s*([^\s]+)/)?.[1]
  const file = join(root, 'packaging/licenses', `Sparkle-${version}.txt`)
  if (!version || !existsSync(file)) throw new Error('Add the exact Sparkle release LICENSE to packaging/licenses after upgrading Sparkle.')
  return `Sparkle ${version}\nSource: https://github.com/sparkle-project/Sparkle/blob/${version}/LICENSE\n\n${readFileSync(file, 'utf8').trim()}`
}

export function renderLicenseNotices(leadingSections: string[], packageSections: PackageSection[], trailingSection: string): string {
  const uses = new Map<string, Set<number>>()
  packageSections.forEach((section, packageIndex) => {
    for (const { text } of section.texts) {
      const packages = uses.get(text) ?? new Set<number>()
      packages.add(packageIndex)
      uses.set(text, packages)
    }
  })
  const sharedNumbers = new Map<string, number>()
  const sharedTexts: string[] = []
  for (const [text, packages] of uses) {
    if (packages.size >= 2) {
      sharedNumbers.set(text, sharedTexts.length + 1)
      sharedTexts.push(text)
    }
  }

  const renderedPackages = packageSections.map((section) => {
    const parts = [section.header]
    for (const { file, text } of section.texts) {
      const shared = sharedNumbers.get(text)
      parts.push(
        shared
          ? `--- ${file} ---\nShared license text ${shared}, printed in full near the end of this file.`
          : `--- ${file} ---\n${text}`,
      )
    }
    if (section.provenance) parts.push(`Upstream source provenance:\n${section.provenance}`)
    return parts.join('\n\n')
  })

  const sections = [...leadingSections, ...renderedPackages]
  if (sharedTexts.length) {
    const parts = [
      'Shared license texts\n\nEach text below applies verbatim to every component above that refers to it by number.',
    ]
    sharedTexts.forEach((text, index) => parts.push(`--- Shared license text ${index + 1} ---\n${text}`))
    sections.push(parts.join('\n\n'))
  }
  sections.push(trailingSection)
  return `${sections.join(separator)}\n`
}

if (import.meta.main) {
  const output = process.argv[2]
  if (!output) throw new Error('Usage: bun scripts/license-notices.ts <output.txt>')
  const packageSections = [...rustNotices(), ...webNotices()]
  const rendered = renderLicenseNotices(
    [
      'CmdPalm licenses and third-party notices\n\nGenerated from resolved dependency sources. Includes build dependencies of the Rust core and web packages whose code may be included in the client. The presence of a notice does not mean every component is shipped. When the same license text applies to more than one component, it is printed once near the end of this file, and the component notices refer to it by number.',
      `CmdPalm\nSource: https://github.com/rahatsagor/CmdPalm\nLicense: AGPL-3.0-only\n\n${readFileSync(join(root, 'LICENSE'), 'utf8').trim()}`,
      sparkleNotices(),
    ],
    packageSections,
    `Standard MIT license form referenced by the objc2 upstream notices\nSource: https://spdx.org/licenses/MIT.txt\nThe MIT option is used for these crates. Upstream author information and licensing policies appear in their individual notices above.\n\n${readFileSync(join(root, 'packaging/licenses/standard/MIT.txt'), 'utf8').trim()}`,
  )
  mkdirSync(dirname(resolve(output)), { recursive: true })
  writeFileSync(output, rendered)
  console.log(`Wrote ${packageSections.length + 1} dependency notices to ${output}`)
}
