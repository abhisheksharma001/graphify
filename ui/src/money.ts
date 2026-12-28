// An amount, in the unit it was charged in (S-144).
//
// A cost has a unit beside it: US dollars, another currency by its ISO 4217 code, or a
// platform's own credits. Nothing here converts one into another — there is no rate in
// this program and no request that could fetch one — and nothing adds two units together.
// What this file does is say an amount in its own unit, and say which amounts a dollar
// figure on the screen does not include.

import { DASH } from './format'

export const USD = 'USD'

const digits = (v: number, places: number) =>
  v.toLocaleString('en-US', { minimumFractionDigits: places, maximumFractionDigits: places })

/** One amount. `$0.42` for dollars, as it always read; `0.42 EUR`; `1,200 credits`.
 *
 * A missing amount is a dash whatever its unit. An amount with no unit keeps its digits
 * and says the unit was never stated: showing it with a `$` would be a guess, and hiding
 * it would lose a number somebody was charged. */
export function amount(v: number | null, unit: string | null, places = 2): string {
  if (v === null) return DASH
  if (unit === USD) return `$${v.toFixed(places)}`
  if (unit === null) return `${digits(v, places)} (unit not stated)`
  // Credits are whole things more often than not; they keep decimals only if they have any.
  const shown = unit === 'credits' && Number.isInteger(v) ? digits(v, 0) : digits(v, places)
  return `${shown} ${unit}`
}

/** A rate per minute, in its own unit: `$0.131/min`, `0.600 EUR/min`. */
export function ratePerMinute(v: number | null, unit: string | null): string {
  return v === null ? DASH : `${amount(v, unit, 3)}/min`
}

/** Costs in one unit that is not US dollars, as the engine lists them. */
export type OtherCost = {
  /** null: stored with no unit at all. */
  currency: string | null
  calls: number
  /** null for the unit-less, which cannot be added even to each other. */
  cost: number | null
}

const calls = (n: number) => `${n} call${n === 1 ? '' : 's'}`

/** One entry, as a clause: `3.00 EUR over 2 calls`. */
export function clause(o: OtherCost): string {
  return o.currency === null
    ? `${calls(o.calls)} priced with no unit stated`
    : `${amount(o.cost, o.currency)} over ${calls(o.calls)}`
}

/** The sentence under a dollar figure that some costs are not part of, or undefined when
 * every cost was in dollars — the ordinary case, which gets no sentence. */
export function otherNote(others: OtherCost[]): string | undefined {
  if (others.length === 0) return undefined
  return (
    `Not in these dollar figures: ${others.map(clause).join('; ')}. ` +
    'Amounts in different units are never added together or converted.'
  )
}
