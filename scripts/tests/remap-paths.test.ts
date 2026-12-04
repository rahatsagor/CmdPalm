import { expect, test } from 'bun:test'
import { spawnSync, type SpawnSyncReturns } from 'node:child_process'
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const SCRIPTS = resolve(import.meta.dir, '..')
const HELPER = join(SCRIPTS, 'remap-paths.sh')
const cargoProbe = spawnSync('/bin/bash', ['-c', 'command -v cargo'], { encoding: 'utf8' })

if (cargoProbe.status !== 0) {
  test.skip('cargo is not on PATH; skipping path remapping tests', () => {})
} else {
  const hostTriple = spawnSync('rustc', ['-vV'], { encoding: 'utf8' })
    .stdout.match(/^host: (.+)$/m)?.[1]
    ?.trim()
  if (!hostTriple) throw new Error('rustc -vV did not report a host triple')

  type Config = 'app-build-array' | 'app-build-string' | 'parent-build-array' | 'app-target'
  type Case = {
    name: string
    space: boolean
    env?: Record<string, string>
    config?: Config
    mapped: boolean
    extra: boolean
    second?: boolean
    tabbed?: boolean
    warning?: boolean
    encodedUnset?: boolean
  }

  const encodedCfg = `--cfg${String.fromCharCode(31)}extra`
  const cases: Case[] = [
    { name: 'a. no flags anywhere', space: false, mapped: true, extra: false },
    { name: 'd. build rustflags array in the crate config', space: false, config: 'app-build-array', mapped: true, extra: true },
    { name: 'd2. build rustflags string in the crate config', space: false, config: 'app-build-string', mapped: true, extra: true },
    { name: 'e. CARGO_BUILD_RUSTFLAGS', space: false, env: { CARGO_BUILD_RUSTFLAGS: '--cfg extra' }, mapped: true, extra: true },
    {
      name: 'e2. string config joins CARGO_BUILD_RUSTFLAGS',
      space: false,
      config: 'app-build-string',
      env: { CARGO_BUILD_RUSTFLAGS: '--cfg second' },
      mapped: true,
      extra: true,
      second: true,
    },
    { name: 'f. build rustflags array in a parent config', space: false, config: 'parent-build-array', mapped: true, extra: true },
    { name: 'g. target rustflags mask build rustflags', space: false, config: 'app-target', mapped: false, extra: true },
    { name: 'b. RUSTFLAGS leaves the caller environment unchanged', space: true, env: { RUSTFLAGS: '--cfg extra' }, mapped: true, extra: true, encodedUnset: true },
    { name: 'c. CARGO_ENCODED_RUSTFLAGS', space: true, env: { CARGO_ENCODED_RUSTFLAGS: encodedCfg }, mapped: true, extra: true },
    { name: 'h. a space in the path warns and leaves cargo unchanged', space: true, config: 'app-build-array', mapped: false, extra: true, warning: true },
    { name: 'j. empty CARGO_ENCODED_RUSTFLAGS wins over RUSTFLAGS', space: false, env: { CARGO_ENCODED_RUSTFLAGS: '', RUSTFLAGS: '--cfg extra' }, mapped: true, extra: false },
  ]

  const tempRoot = realpathSync(tmpdir())
  // TMPDIR may itself contain a space; the cases that need a plain path then use a system temp folder.
  const plainRoot = [tmpdir(), '/tmp', '/var/tmp']
    .map((dir) => {
      try {
        return realpathSync(dir)
      } catch {
        return undefined
      }
    })
    .find((dir) => dir !== undefined && !/\s/.test(dir))

  function shellQuote(value: string): string {
    return `'${value.replace(/'/g, "'\\''")}'`
  }

  function makeRoot(space: boolean): string {
    if (!space && !plainRoot) throw new Error('no temp folder without whitespace')
    const root = realpathSync(mkdtempSync(join(space ? tempRoot : plainRoot!, space ? 'cmdpalm remap-' : 'cmdpalm-remap-')))
    if (!space) expect(root).not.toMatch(/\s/)
    return root
  }

  function writeCrate(root: string): { app: string; dep: string } {
    const app = join(root, 'app')
    const dep = join(root, 'dep')
    mkdirSync(join(app, 'src'), { recursive: true })
    mkdirSync(join(dep, 'src'), { recursive: true })
    writeFileSync(
      join(app, 'Cargo.toml'),
      '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\ndep = { path = "../dep" }\n\n[lints.rust]\nunexpected_cfgs = "allow"\n',
    )
    writeFileSync(join(dep, 'Cargo.toml'), '[package]\nname = "dep"\nversion = "0.1.0"\nedition = "2021"\n')
    writeFileSync(join(dep, 'src/lib.rs'), 'pub fn here() -> &\'static str { file!() }\n')
    writeFileSync(
      join(app, 'src/main.rs'),
      'fn main() {\n    println!("{}", dep::here());\n    println!("{}", cfg!(extra));\n    println!("{}", cfg!(second));\n    println!("{}", cfg!(tabbed = "a\\tb"));\n}\n',
    )
    return { app, dep }
  }

  function writeConfig(root: string, app: string, config: Config | undefined): void {
    if (config === 'app-build-array' || config === 'app-build-string' || config === 'app-target') {
      mkdirSync(join(app, '.cargo'), { recursive: true })
      if (config === 'app-build-array') {
        writeFileSync(join(app, '.cargo/config.toml'), '[build]\nrustflags = ["--cfg", "extra"]\n')
      } else if (config === 'app-build-string') {
        writeFileSync(join(app, '.cargo/config.toml'), '[build]\nrustflags = "--cfg extra"\n')
      } else {
        writeFileSync(join(app, '.cargo/config.toml'), `[target.${hostTriple}]\nrustflags = ["--cfg", "extra"]\n`)
      }
    } else if (config === 'parent-build-array') {
      mkdirSync(join(root, '.cargo'), { recursive: true })
      writeFileSync(join(root, '.cargo/config.toml'), '[build]\nrustflags = ["--cfg", "extra"]\n')
    }
  }

  function environment(targetDir: string, additions: Record<string, string> = {}): NodeJS.ProcessEnv {
    const env: NodeJS.ProcessEnv = { ...process.env, CARGO_TARGET_DIR: targetDir }
    delete env.CARGO_ENCODED_RUSTFLAGS
    delete env.RUSTFLAGS
    delete env.CARGO_BUILD_RUSTFLAGS
    for (const key of Object.keys(env)) {
      if (/^CARGO_TARGET_.*_RUSTFLAGS$/.test(key)) delete env[key]
    }
    return { ...env, ...additions }
  }

  function lines(result: SpawnSyncReturns<string>): string[] {
    return result.stdout.trim().split('\n')
  }

  function runPlain(app: string, targetDir: string, env: Record<string, string>): SpawnSyncReturns<string> {
    return spawnSync('cargo', ['run', '--quiet', '--offline'], {
      cwd: app,
      env: environment(targetDir, env),
      encoding: 'utf8',
    })
  }

  function runHelper(app: string, dep: string, targetDir: string, env: Record<string, string> = {}, encodedUnset = false): SpawnSyncReturns<string> {
    const command = [
      'set -euo pipefail',
      `source ${shellQuote(HELPER)}`,
      `cargo_remapped ${shellQuote(`${dep}=/mapped`)} -- run --quiet --offline`,
    ]
    if (encodedUnset) command.push('printf "encoded:%s\\n" "${CARGO_ENCODED_RUSTFLAGS-unset}"')
    return spawnSync('/bin/bash', ['-c', command.join('; ')], {
      cwd: app,
      env: environment(targetDir, env),
      encoding: 'utf8',
    })
  }

  function prepare(options: Case): { root: string; app: string; dep: string } {
    const root = makeRoot(options.space)
    const { app, dep } = writeCrate(root)
    writeConfig(root, app, options.config)
    return { root, app, dep }
  }

  function runCase(options: Case): void {
    const { root, app, dep } = prepare(options)
    try {
      const result = runHelper(app, dep, join(root, 'target'), options.env, options.encodedUnset)
      expect(result.status, result.stderr).toBe(0)
      const output = lines(result)
      expect(output[0]?.startsWith('/mapped'), result.stdout).toBe(options.mapped)
      expect(output[1], result.stdout).toBe(String(options.extra))
      expect(output[2], result.stdout).toBe(String(options.second ?? false))
      expect(output[3], result.stdout).toBe(String(options.tabbed ?? false))
      if (options.encodedUnset) expect(output[4], result.stdout).toBe('encoded:unset')
      if (options.warning) expect(result.stderr).toContain('not remapping build paths')
      if (!options.mapped) expect(output[0]?.startsWith(root), result.stdout).toBe(true)
    } finally {
      rmSync(root, { recursive: true, force: true })
    }
  }

  for (const options of cases) {
    const run = options.space || plainRoot ? test : test.skip
    run(options.name, () => runCase(options))
  }

  const plainTest = plainRoot ? test : test.skip
  plainTest('k. empty RUSTFLAGS matches plain Cargo and still maps', () => {
    const options: Case = { name: 'k', space: false, config: 'app-build-array', mapped: true, extra: false }
    const { root, app, dep } = prepare(options)
    try {
      const env = { RUSTFLAGS: '' }
      const plain = runPlain(app, join(root, 'target-plain'), env)
      const remapped = runHelper(app, dep, join(root, 'target-helper'), env)
      expect(plain.status, plain.stderr).toBe(0)
      expect(remapped.status, remapped.stderr).toBe(0)
      const plainOutput = lines(plain)
      const remappedOutput = lines(remapped)
      expect(plainOutput[1], plain.stdout).toBe('false')
      expect(remappedOutput[1], remapped.stdout).toBe(plainOutput[1])
      expect(remappedOutput[0]?.startsWith('/mapped'), remapped.stdout).toBe(true)
    } finally {
      rmSync(root, { recursive: true, force: true })
    }
  })

  test('l. RUSTFLAGS keeps a tab inside one flag value', () => {
    const root = makeRoot(true)
    const { app, dep } = writeCrate(root)
    try {
      const env = { RUSTFLAGS: `--cfg extra --cfg tabbed="a\tb"` }
      const plain = runPlain(app, join(root, 'target-plain'), env)
      const remapped = runHelper(app, dep, join(root, 'target-helper'), env)
      expect(plain.status, plain.stderr).toBe(0)
      expect(remapped.status, remapped.stderr).toBe(0)
      const plainOutput = lines(plain)
      const remappedOutput = lines(remapped)
      expect(plainOutput.slice(1), plain.stdout).toEqual(['true', 'false', 'true'])
      expect(remappedOutput.slice(1), remapped.stdout).toEqual(plainOutput.slice(1))
      expect(remappedOutput[0]?.startsWith('/mapped'), remapped.stdout).toBe(true)
    } finally {
      rmSync(root, { recursive: true, force: true })
    }
  })
}
