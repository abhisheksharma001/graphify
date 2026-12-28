// S-110: the drawer reads the engine's timeline and nothing provider-shaped.

import { describe, expect, test } from 'vitest'

import { invocations, lines } from './timeline'
import type { TimelineEvent } from './timeline'

const said = (role: TimelineEvent['role'], text: string | null, at_s: number | null = null) =>
  ({ at_s, role, text, name: null, failed: null }) satisfies TimelineEvent

const tool = (
  role: 'tool_call' | 'tool_result',
  name: string | null,
  text: string | null,
  failed: boolean | null = null,
  at_s: number | null = null,
) => ({ at_s, role, text, name, failed }) satisfies TimelineEvent

describe('the transcript', () => {
  test('is the speech, in order, by role', () => {
    const got = lines([
      said('agent', 'How can I help?', 0.7),
      tool('tool_call', 'lookup', '{}'),
      said('user', 'I need a person.', 7.2),
      said('system', 'transferred'),
    ])

    expect(got).toEqual([
      { role: 'agent', text: 'How can I help?' },
      { role: 'user', text: 'I need a person.' },
      { role: 'system', text: 'transferred' },
    ])
  })

  test('has no line for an event with nothing said', () => {
    expect(lines([said('user', null), said('agent', '   ')])).toEqual([])
  })

  test('keeps a colon inside a sentence inside the sentence', () => {
    // The old parser had to work out who was speaking from the text. Now the role is a
    // field, so nothing in the text can be mistaken for one.
    const got = lines([said('user', 'User: that is what it says on my bill')])

    expect(got).toEqual([{ role: 'user', text: 'User: that is what it says on my bill' }])
  })
})

describe('the tool calls', () => {
  test('pair each call with its result', () => {
    const got = invocations([
      tool('tool_call', 'lookup', '{"ref":"A1"}', false, 4),
      said('agent', 'One moment.'),
      tool('tool_result', 'lookup', 'found', false, 5.5),
    ])

    expect(got).toEqual([
      { name: 'lookup', at_s: 4, failed: false, arguments: '{"ref":"A1"}', result: 'found' },
    ])
  })

  test('give the first result to the first call of that name', () => {
    const got = invocations([
      tool('tool_call', 'lookup', 'first'),
      tool('tool_call', 'lookup', 'second'),
      tool('tool_result', 'lookup', 'one'),
      tool('tool_result', 'lookup', 'two'),
    ])

    expect(got.map((c) => [c.arguments, c.result])).toEqual([
      ['first', 'one'],
      ['second', 'two'],
    ])
  })

  test('leave a call nobody answered with no result and no outcome', () => {
    const [call] = invocations([tool('tool_call', 'move', '{}')])

    expect(call.result).toBeNull()
    // Not false. Nobody said it worked.
    expect(call.failed).toBeNull()
  })

  test('take the outcome from the result when the call had none', () => {
    const [call] = invocations([
      tool('tool_call', 'move', '{}', null),
      tool('tool_result', 'move', 'error: slot taken', true),
    ])

    expect(call.failed).toBe(true)
  })

  test('show a result that has no call rather than drop it', () => {
    const got = invocations([tool('tool_result', 'orphan', 'error: timeout', true)])

    expect(got).toEqual([
      { name: 'orphan', at_s: null, failed: true, arguments: null, result: 'error: timeout' },
    ])
  })

  test('are none on a call that made none', () => {
    expect(invocations([said('user', 'hello')])).toEqual([])
  })
})
