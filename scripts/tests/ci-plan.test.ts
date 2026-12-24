import { afterEach, beforeEach, expect, test } from 'bun:test'
import { execFileSync, spawnSync } from 'node:child_process'
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'

const scripts = resolve(import.meta.dir, '..')
let repo: string
let base: string

function git(...args: string[]) {
  return execFileSync('git', args, { cwd: repo, encoding: 'utf8' }).trim()
}

function commit(...paths: string[]) {
  for (const path of paths) {
    mkdirSync(dirname(join(repo, path)), { recursive: true })
    writeFileSync(join(repo, path), path)
  }
  git('add', '-A')
  git('-c', 'user.name=Test', '-c', 'user.email=test@example.org', '-c', 'commit.gpgSign=false', 'commit', '-qm', 'fixture')
  return git('rev-parse', 'HEAD')
}

beforeEach(() => {
  repo = mkdtempSync(join(tmpdir(), 'cmdpalm-ci-'))
  git('init', '-q', '-b', 'main')
  base = commit('README.md', 'core/src/old.rs')
})
afterEach(() => rmSync(repo, { recursive: true, force: true }))

function plan(head: string, extra: Record<string, string> = {}) {
  const result = spawnSync(join(scripts, 'ci-plan.sh'), [], {
    cwd: repo,
    encoding: 'utf8',
    env: {
      ...process.env, SELECTIVE: 'true', GITHUB_EVENT_NAME: 'push', GITHUB_REF: 'refs/heads/main',
      BASE_SHA: base, HEAD_SHA: head, ...extra,
    },
  })
  expect(result.status).toBe(0)
  const outputs = Object.fromEntries(result.stdout.trim().split('\n').map(line => line.split('=')))
  expect(Object.keys(outputs).sort()).toEqual(['app', 'core', 'release', 'web'])
  expect(Object.values(outputs).every(v => v === 'true' || v === 'false')).toBe(true)
  return Object.keys(outputs).filter(key => outputs[key] === 'true').sort()
}

const all = ['app', 'core', 'release', 'web']
const integration = ['app', 'core', 'web']
test.each([
  { files: ['web/src/views/Display.vue', 'docs/media/social/github.gif'], jobs: ['web'] },
  { files: ['web/test/a file\nwith newline.ts'], jobs: ['web'] },
  { files: ['apple/CmdPalm/UI/MenuPanel.swift'], jobs: ['app'] },
  { files: ['core/src/prefs.rs'], jobs: ['app', 'core'] },
  { files: ['web/src/App.vue', 'core/src/store.rs'], jobs: integration },
  { files: ['web/src/lib/protocol.ts'], jobs: integration },
  { files: ['core/src/protocol.rs'], jobs: integration },
  { files: ['apple/project.yml'], jobs: all },
  { files: ['Cargo.lock'], jobs: all },
  { files: ['web/bun.lock'], jobs: all },
  { files: ['.github/workflows/ci.yml'], jobs: all },
  { files: ['packaging/licenses/rust/pkg/LICENSE.md'], jobs: all },
  { files: ['scripts/build-app.sh', 'web/src/App.vue'], jobs: all },
  { files: ['unknown/input'], jobs: all },
])('selects checks for $files', ({ files, jobs }) => {
  expect(plan(commit(...files))).toEqual([...jobs])
})

test('a rename into docs still checks the removed source', () => {
  git('mv', 'core/src/old.rs', 'old.md')
  expect(plan(commit('web/src/main.ts'))).toEqual(integration)
})

test('a PR includes earlier commits on the branch and excludes unrelated base changes', () => {
  git('checkout', '-qb', 'feature')
  commit('apple/CmdPalm/UI/Menu.swift')
  const head = commit('web/src/main.ts')
  git('checkout', '-q', 'main')
  const changedBase = commit('Cargo.toml')
  expect(plan(head, { GITHUB_EVENT_NAME: 'pull_request', BASE_SHA: changedBase })).toEqual(['app', 'web'])
})

test('manual, tag, reusable and uncertain comparisons require all checks', () => {
  const head = commit('web/src/main.ts')
  expect(plan(head, { SELECTIVE: 'false' })).toEqual(all)
  expect(plan(head, { GITHUB_REF: 'refs/tags/v1.2.1' })).toEqual(all)
  expect(plan(head, { GITHUB_EVENT_NAME: 'workflow_dispatch' })).toEqual(all)
  expect(plan(head, { GITHUB_EVENT_NAME: 'workflow_call' })).toEqual(all)
  expect(plan(head, { BASE_SHA: '0'.repeat(40) })).toEqual(all)
  expect(plan(head, { BASE_SHA: '' })).toEqual(all)
  expect(plan(base)).toEqual(all)
})

test('versioned and signing builds reject prepared CI inputs', () => {
  for (const args of [['--version', '1.2.1'], []]) {
    const result = spawnSync(join(scripts, 'build-app.sh'), ['--ci-prepared', ...args], {
      env: { ...process.env, GITHUB_ACTIONS: 'true', CMDPALM_SIGN_IDENTITY: args.length ? '' : 'test' },
      encoding: 'utf8',
    })
    expect(result.status).toBe(2)
    expect(result.stderr).toContain('--ci-prepared requires')
  }
})

test('prepared native inputs must include a nonempty library and all three bindings', () => {
  const check = join(repo, 'scripts/build-core.sh')
  mkdirSync(dirname(check))
  copyFileSync(join(scripts, 'build-core.sh'), check)
  const paths = [
    'target/aarch64-apple-darwin/release/libcmdpalm_core.a',
    'apple/Generated/cmdpalm_core.swift',
    'apple/Generated/cmdpalm_coreFFI.h',
    'apple/Generated/cmdpalm_coreFFI.modulemap',
  ]
  const verify = () => spawnSync('bash', [check, '--check'], { cwd: repo }).status
  for (const path of paths) {
    const file = join(repo, path)
    mkdirSync(dirname(file), { recursive: true })
    writeFileSync(file, '')
    expect(verify()).toBe(1)
    writeFileSync(file, 'present')
  }
  expect(verify()).toBe(0)
})
