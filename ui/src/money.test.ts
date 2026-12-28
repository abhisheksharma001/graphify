import { expect, test } from 'vitest'
import { amount, clause, otherNote, ratePerMinute } from './money'

test('an amount is said in its own unit', () => {
  expect(amount(0.42, 'USD')).toBe('$0.42')
  expect(amount(0.42, 'EUR')).toBe('0.42 EUR')
  expect(amount(1200, 'credits')).toBe('1,200 credits')
  expect(amount(12.5, 'credits')).toBe('12.50 credits')
})

test('a missing amount is a dash whatever its unit, and never a zero', () => {
  expect(amount(null, 'USD')).toBe('—')
  expect(amount(null, 'EUR')).toBe('—')
  expect(amount(null, null)).toBe('—')
  // A real zero is a real amount.
  expect(amount(0, 'USD')).toBe('$0.00')
})

test('an amount with no unit is not given a dollar sign', () => {
  expect(amount(3, null)).toBe('3.00 (unit not stated)')
  expect(amount(3, null)).not.toContain('$')
})

test('a rate keeps the unit of its amount', () => {
  expect(ratePerMinute(0.1314, 'USD')).toBe('$0.131/min')
  expect(ratePerMinute(0.6, 'EUR')).toBe('0.600 EUR/min')
  expect(ratePerMinute(null, 'EUR')).toBe('—')
})

test('the note lists each unit by itself and says nothing was converted', () => {
  expect(otherNote([])).toBeUndefined()
  expect(
    otherNote([
      { currency: 'EUR', calls: 2, cost: 3 },
      { currency: 'credits', calls: 1, cost: 1000 },
    ]),
  ).toBe(
    'Not in these dollar figures: 3.00 EUR over 2 calls; 1,000 credits over 1 call. ' +
      'Amounts in different units are never added together or converted.',
  )
  expect(clause({ currency: null, calls: 2, cost: null })).toBe(
    '2 calls priced with no unit stated',
  )
})
