// What a card on the dashboard is, before anything has decided to draw it.
//
// Its own file, and not part of the chart chrome, because this is the one thing the
// dashboard and the charts have to agree on: the charts say what the cards are, the
// dashboard says which of them appear and in what order, and neither needs to know
// anything else about the other.

import { createElement } from 'react'
import type { ReactNode } from 'react'
import type { Source } from '../api'
import { gap } from '../reports'
import NotReported from './NotReported'

/** One card, and the id the saved layout knows it by.
 *
 * The id is what persists, so it is written down rather than derived from the title:
 * rewording a chart must not turn it back on for everyone who had turned it off. */
export type Entry = {
  id: string
  title: string
  /** A chart that reads across the whole span rather than across one measure of it, and
   * so spans the pack instead of sitting in a column of it. */
  wide?: boolean
  node: ReactNode
}

/** One entry, with its title written once: the menu shows it and the card's own heading is
 * it, so the two can never come to disagree about what a chart is called. */
export function card(id: string, title: string, node: (title: string) => ReactNode): Entry {
  return { id, title, node: node(title) }
}

/** A card over columns a source may not fill (S-142). `needs` is every column the chart
 * reads. A source that fills none of them gets the reason where the chart would be; one
 * that fills some gets the chart, handed a note naming the series that will never appear.
 * A source nobody has described gets the chart as it always was. */
export function reported(
  id: string,
  title: string,
  needs: string[],
  source: Source | null,
  stale: boolean,
  node: (title: string, note: string | undefined) => ReactNode,
): Entry {
  const g = gap(needs, source)
  return card(id, title, (t) =>
    g?.all
      ? createElement(NotReported, { title: t, reason: g.text, stale })
      : node(t, g?.text),
  )
}
