import { expect, test } from 'bun:test'

import { renderLicenseNotices, type PackageSection } from '../license-notices'

function packageSection(name: string, file: string, text: string): PackageSection {
  return { header: `${name}\nLicense: MIT`, texts: [{ file, text }] }
}

test('a text in two packages is printed once and both refer to the same number', () => {
  const rendered = renderLicenseNotices(
    ['intro'],
    [packageSection('one', 'LICENSE', 'shared text'), packageSection('two', 'LICENSE.txt', 'shared text')],
    'trailing',
  )
  expect(rendered).toContain('--- LICENSE ---\nShared license text 1, printed in full near the end of this file.')
  expect(rendered).toContain('--- LICENSE.txt ---\nShared license text 1, printed in full near the end of this file.')
  expect(rendered).toContain('Shared license texts\n\nEach text below applies verbatim')
  expect(rendered).toContain('--- Shared license text 1 ---\nshared text')
  expect(rendered.indexOf('shared text')).toBe(rendered.lastIndexOf('shared text'))
  expect(rendered.indexOf('Shared license texts')).toBeLessThan(rendered.indexOf('trailing'))
})

test('a single-use text stays inline', () => {
  const rendered = renderLicenseNotices(['intro'], [packageSection('one', 'LICENSE', 'only once')], 'trailing')
  expect(rendered).toContain('--- LICENSE ---\nonly once')
  expect(rendered).not.toContain('Shared license texts')
})

test('shared numbering follows first appearance', () => {
  const rendered = renderLicenseNotices(
    ['intro'],
    [
      { header: 'one\nLicense: MIT', texts: [{ file: 'A', text: 'first shared' }, { file: 'B', text: 'second shared' }] },
      { header: 'two\nLicense: MIT', texts: [{ file: 'C', text: 'second shared' }, { file: 'D', text: 'first shared' }] },
    ],
    'trailing',
  )
  expect(rendered).toContain('--- Shared license text 1 ---\nfirst shared')
  expect(rendered).toContain('--- Shared license text 2 ---\nsecond shared')
  expect(rendered).toContain('--- C ---\nShared license text 2, printed in full near the end of this file.')
  expect(rendered).toContain('--- D ---\nShared license text 1, printed in full near the end of this file.')
})

test('texts differing only in whitespace are not merged', () => {
  const rendered = renderLicenseNotices(
    ['intro'],
    [packageSection('one', 'A', 'same words\n\nwith a break'), packageSection('two', 'B', 'same words\nwith a break')],
    'trailing',
  )
  expect(rendered).not.toContain('Shared license texts')
  expect(rendered).toContain('--- A ---\nsame words\n\nwith a break')
  expect(rendered).toContain('--- B ---\nsame words\nwith a break')
})
