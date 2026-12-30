// The stylesheet, read as text (S-168).
//
// Mostly the inks, measured. The stylesheet's colours are tokens, declared three times:
// once for light, and twice for dark — for the OS setting and for an explicit
// `data-theme`. What is held here is the arithmetic WCAG 2.1 asks of them, worked out from
// the file itself: text at 4.5:1 on every background the page puts it on, the edge of a
// field and the focus ring at 3:1.
//
// A browser would measure the same thing and is not here; the numbers are a property of
// six-digit colours and need nothing but the stylesheet. The backgrounds are the page's
// own four: the page, a card's surface, and the wash that sits over either — a pressed
// preset, a caller's line in a transcript, a row under the pointer.
//
// The last block is not arithmetic. It names the declarations a browser was used to check
// — the header that wraps, the forms that fit a phone, the 24px targets — so that none of
// them can be taken out quietly.
//
// One test reads a second file: the PDF's inks are declared in `pdf/doc.ts`, because paper
// has no stylesheet, and they are held to the same arithmetic on white.

import { describe, expect, test } from 'vitest'

import sheet from './index.css?raw'
import pdf from './pdf/doc.ts?raw'

/** The stylesheet with its comments taken out: what is asserted is what it declares. */
const css = sheet.replace(/\/\*[\s\S]*?\*\//g, '')

type Rgb = [number, number, number]

/** The declarations of one block, by name. */
function tokens(block: string): Record<string, string> {
  const out: Record<string, string> = {}
  for (const m of block.matchAll(/(--[a-z0-9-]+):\s*([^;]+);/g)) out[m[1]] = m[2].trim()
  return out
}

/** The body of the rule that starts at `opening`, to its closing brace. */
function body(opening: string): string {
  const at = css.indexOf(opening)
  if (at < 0) throw new Error(`the stylesheet has no "${opening}"`)
  const start = css.indexOf('{', at + opening.length - 1)
  return css.slice(start + 1, css.indexOf('}', start))
}

const light = tokens(body(':root {'))
/** Dark, as the OS asks for it and as `data-theme` asks for it. */
const darks = {
  'prefers-color-scheme: dark': tokens(body(":root:where(:not([data-theme='light'])) {")),
  "data-theme='dark'": tokens(body(":root[data-theme='dark'] {")),
}

const hex = (value: string): Rgb => {
  const m = /^#([0-9a-f]{6})$/i.exec(value)
  if (!m) throw new Error(`not a six-digit colour: ${value}`)
  return [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16)) as Rgb
}

/** `rgba(r, g, b, a)` laid over an opaque colour. */
function over(wash: string, under: Rgb): Rgb {
  const m = /^rgba\((\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\)$/.exec(wash)
  if (!m) throw new Error(`not an rgba colour: ${wash}`)
  const a = Number(m[4])
  return [0, 1, 2].map((i) => Number(m[i + 1]) * a + under[i] * (1 - a)) as Rgb
}

const channel = (c: number) => {
  const v = c / 255
  return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
}
const luminance = ([r, g, b]: Rgb) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)

/** WCAG's contrast ratio, lighter over darker. */
function ratio(a: Rgb, b: Rgb): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x)
  return (hi + 0.05) / (lo + 0.05)
}

/** Everything text is drawn on in one scheme. */
function backgrounds(t: Record<string, string>): Record<string, Rgb> {
  const surface = hex(t['--surface'])
  const page = hex(t['--page'])
  return {
    surface,
    page,
    'a wash over the surface': over(t['--wash'], surface),
    'a wash over the page': over(t['--wash'], page),
  }
}

const schemes: [string, Record<string, string>][] = [['light', light], ...Object.entries(darks)]

describe.each(schemes)('%s', (_name, t) => {
  test.each(['--ink', '--ink-2', '--ink-muted', '--ink-error'])(
    '%s is text: 4.5:1 on everything it is written on',
    (ink) => {
      for (const [where, bg] of Object.entries(backgrounds(t))) {
        expect(ratio(hex(t[ink]), bg), `${ink} on ${where}`).toBeGreaterThanOrEqual(4.5)
      }
    },
  )

  test('the edge of a field is 3:1 against the surface it is filled with and the page under it', () => {
    const { surface, page } = backgrounds(t)
    expect(ratio(hex(t['--edge']), surface), 'on the surface').toBeGreaterThanOrEqual(3)
    expect(ratio(hex(t['--edge']), page), 'on the page').toBeGreaterThanOrEqual(3)
  })

  test('the focus ring is 3:1 against everything it is drawn over', () => {
    for (const [where, bg] of Object.entries(backgrounds(t))) {
      expect(ratio(hex(t['--g-assistant']), bg), where).toBeGreaterThanOrEqual(3)
    }
  })
})

test('dark is declared twice and says the same thing both times', () => {
  // Two copies on purpose, so a toggle can win in either direction. A token changed in
  // one and not the other is a page that looks right on the author's machine only.
  expect(darks["data-theme='dark'"]).toEqual(darks['prefers-color-scheme: dark'])
  expect(Object.keys(darks["data-theme='dark'"]).sort()).toEqual(Object.keys(light).sort())
})

test('a downloaded page is printed in inks that read on paper, and its quiet one is the screen’s', () => {
  // Paper has no stylesheet, so the PDF declares its greys itself — and the quiet one was
  // left behind when the screen's was darkened. It is the labels, a table's heads and
  // the footer, at 7.5pt and 8.5pt.
  const inks = Object.fromEntries(
    [...pdf.matchAll(/^const (INK|INK_2|MUTED) = '(#[0-9a-f]{6})'$/gm)].map((m) => [m[1], m[2]]),
  )
  expect(Object.keys(inks).sort()).toEqual(['INK', 'INK_2', 'MUTED'])
  for (const [name, value] of Object.entries(inks)) {
    expect(ratio(hex(value), [255, 255, 255]), `${name} on white`).toBeGreaterThanOrEqual(4.5)
  }
  expect(inks.MUTED).toBe(light['--ink-muted'])
})

type Rule = { selectors: string[]; body: string }

/** Every rule in a piece of the stylesheet, as its selector list and its declarations. A
 * rule inside a media query is one of these too; the query's own line is not. */
const rulesOf = (text: string): Rule[] =>
  [...text.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({
    selectors: m[1].split(',').map((s) => s.trim().replace(/\s+/g, ' ')),
    body: m[2],
  }))

const rules = rulesOf(css)

/** Every value `property` is given in a rule whose selector list names `selector`. */
const declared = (selector: string, property: string, among: Rule[] = rules) =>
  among
    .filter((r) => r.selectors.includes(selector))
    .flatMap((r) => [...r.body.matchAll(new RegExp(`(?:^|;|\\s)${property}:\\s*([^;]+);`, 'g'))])
    .map((m) => m[1].trim())

/** The rules inside the at-rule that starts at `opening`. */
function within(opening: string): Rule[] {
  const at = css.indexOf(opening)
  if (at < 0) throw new Error(`the stylesheet has no "${opening}"`)
  let depth = 0
  for (let i = css.indexOf('{', at); i < css.length; i += 1) {
    if (css[i] === '{') depth += 1
    if (css[i] === '}' && (depth -= 1) === 0) return rulesOf(css.slice(css.indexOf('{', at) + 1, i))
  }
  throw new Error(`"${opening}" is never closed`)
}

describe('what wears the inks', () => {
  test('an error is written in the error ink, not in a series hue', () => {
    // Text wears a text ink. The `llm-error` red is a mark's colour: 3.85:1 on the light
    // surface, and a hue the ended-group chart is already using to mean something else.
    expect(declared('.error', 'color')).toEqual(['var(--ink-error)'])
    expect(declared('.notices h2', 'color')).toEqual(['var(--ink-error)'])
    expect(declared('.verdicts dd.short', 'color')).toEqual(['var(--ink-error)'])
  })

  test('no text is coloured with a series or ended-group hue', () => {
    const coloured = [...css.matchAll(/(?:^|[;{\s])color:\s*var\((--(?:g|s)-[a-z0-9-]+)\)/g)]
    expect(coloured.map((m) => m[1])).toEqual([])
  })

  test('a placeholder is written in the muted ink rather than the browser’s own grey', () => {
    expect(declared('::placeholder', 'color')).toEqual(['var(--ink-muted)'])
    expect(declared('::placeholder', 'opacity')).toEqual(['1'])
  })

  test('every field is outlined with the edge, and none with the chart’s axis line', () => {
    const outlined = rules.filter((r) =>
      /(?:^|;|\s)border:\s*1px solid var\(--(?:axis|edge)\)/.test(r.body),
    )
    expect(outlined.map((r) => r.selectors.join(', '))).toEqual([
      'input, select, button',
      '.close',
      '.wizard textarea',
      '.rule-edit',
      '.ask textarea',
    ])
    for (const r of outlined) expect(r.body).toContain('var(--edge)')
  })

  test('the one transition on the page is switched off for a reader who asked for no motion', () => {
    const moving = [...css.matchAll(/transition:\s*([^;]+);/g)].map((m) => m[1].trim())
    // One that moves, and the one that stops it.
    expect(moving).toEqual(['opacity 120ms ease-out', 'none'])
    const reduced = css.slice(css.indexOf('@media (prefers-reduced-motion: reduce)'))
    expect(reduced.slice(0, reduced.indexOf('}'))).toMatch(/\.stale\s*\{\s*transition:\s*none;/)
    expect(css).not.toMatch(/animation:/)
  })
})

// What only a browser can measure — that nothing is wider than a phone, that a target is
// 24px — was measured in one (S-168). These hold the declarations that made it so, so the
// rule that fixed a screen cannot be taken out without something saying which screen.
describe('what a narrow screen, a finger and a keyboard are owed', () => {
  test('the header wraps instead of pushing every screen sideways', () => {
    // Six tabs are 467px of header on a 390px phone.
    expect(declared('.top', 'flex-wrap')).toEqual(['wrap'])
    expect(declared('.top nav', 'flex-wrap')).toEqual(['wrap'])
    // Between tabs, never inside one.
    expect(declared('.top .tab', 'white-space')).toEqual(['nowrap'])
  })

  test('on a phone a settings form is one column, and no field is wider than its card', () => {
    const phone = within('@media (max-width: 480px)')
    expect(declared('.add-org', 'grid-template-columns', phone)).toEqual(['minmax(0, 1fr)'])
    expect(declared('.import', 'grid-template-columns', phone)).toEqual(['minmax(0, 1fr)'])
    expect(declared('.key', 'grid-template-columns', phone)).toEqual(['auto minmax(0, 1fr) auto'])
    expect(declared('.key > label', 'grid-column', phone)).toEqual(['1 / -1'])
    // A bare `1fr` is as wide as the widest thing in it, and a file picker is wider than
    // a phone: every track that holds a field may shrink to nothing, and so may the field.
    for (const form of ['.key', '.add-org', '.import']) {
      for (const columns of declared(form, 'grid-template-columns')) {
        expect(columns, form).toContain('minmax(0, 1fr)')
        expect(columns.replace(/minmax\(0, 1fr\)/g, ''), form).not.toContain('1fr')
      }
    }
    for (const field of ['.key > input', '.add-org > input', '.add-org > select', '.import > input', '.import > select']) {
      expect(declared(field, 'min-width'), field).toEqual(['0'])
    }
  })

  test('the new-org form’s heading is a line of its own, not the first cell of its grid', () => {
    // In a cell it pushed every label one place along, beside the field after its own.
    expect(declared('.add-org > h3', 'grid-column')).toEqual(['1 / -1'])
  })

  test('the two smallest things to press are 24px to hit', () => {
    expect(declared('.chart-menu .nudge', 'min-width')).toEqual(['24px'])
    expect(declared('.chart-menu .nudge', 'min-height')).toEqual(['24px'])
    // An 18px line, three more above and below, handed back as margin so the row is no taller.
    expect(declared('.row-open', 'padding')).toEqual(['3px 0'])
    expect(declared('.row-open', 'margin')).toEqual(['-3px 0'])
  })

  test('every kind of control wears the one focus ring', () => {
    const ringed = rules.filter((r) => /outline:\s*2px solid var\(--g-assistant\)/.test(r.body))
    expect(ringed.flatMap((r) => r.selectors)).toEqual([
      'input:focus-visible',
      'select:focus-visible',
      'button:focus-visible',
      'a:focus-visible',
      '[tabindex]:focus-visible',
      '.wizard textarea:focus-visible',
      '.rule-edit:focus-visible',
      '.ask textarea:focus-visible',
    ])
  })

  test('a name is on the left in every table, and only numbers line up on the right', () => {
    expect(declared('th.name', 'text-align')).toEqual(['left'])
    expect(declared('td.name', 'text-align')).toEqual(['left'])
  })
})
