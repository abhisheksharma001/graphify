// A table wider than its card scrolls sideways inside the card, and never the page.
//
// While it does, the box is one more thing a keyboard has to be able to reach: the arrow
// keys scroll whatever has the focus, and a table of text has nothing in it to focus. Two
// browsers make an overflowing box a tab stop on their own and one does not — in that one
// the columns past the edge could not be read without a pointer (S-168). So it is said
// here, and only while there is something to scroll to: a stop on every table that fits
// would be a dozen stops down the dashboard for nothing.
//
// A stop needs a name, and a box needs a role to be named as; `region` is the one a
// scrolling box of content has.

import { useEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'

export default function ScrollX({
  label,
  children,
}: {
  /** What the box holds, in the words of the card it is in. */
  label: string
  children: ReactNode
}) {
  const box = useRef<HTMLDivElement>(null)
  const [wide, setWide] = useState(false)

  useEffect(() => {
    const el = box.current
    if (!el) return
    // A pixel of slack: both widths are rounded, and a table that exactly fits can read
    // as one wider than its box.
    const measure = () => setWide(el.scrollWidth > el.clientWidth + 1)
    measure()
    // Not in every engine this is run under; without it the box is measured once.
    if (typeof ResizeObserver === 'undefined') return
    // The box changes with the window and what is in it changes with the data: either
    // can start or end the overflow.
    const seen = new ResizeObserver(measure)
    seen.observe(el)
    for (const child of el.children) seen.observe(child)
    return () => seen.disconnect()
  }, [])

  return (
    <div
      className="scroll-x"
      ref={box}
      {...(wide ? { tabIndex: 0, role: 'region', 'aria-label': label } : {})}
    >
      {children}
    </div>
  )
}
