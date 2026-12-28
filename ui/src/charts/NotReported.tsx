// A chart whose column the source never fills (S-142).
//
// The card stays where the chart would be and says why there is no chart. Dropping it
// would say the dashboard has no such chart; drawing it empty would leave a reader to
// decide whether the calls were free, instant and never transferred. Neither is true:
// the source does not say, and that is the thing to show.

export default function NotReported({
  title,
  reason,
  stale,
}: {
  title: string
  /** `gap(...).text`: which source, and which columns it does not fill. */
  reason: string
  stale: boolean
}) {
  return (
    <section className="card">
      <h2>{title}</h2>
      <div className={stale ? 'stale' : undefined}>
        <p className="notice not-reported">
          <b>Not reported by this source.</b> {reason} That is not a zero: there is no
          number here to draw.
        </p>
      </div>
    </section>
  )
}
