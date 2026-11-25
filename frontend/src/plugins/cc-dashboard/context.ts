import { useEffect } from 'react'
import { naru } from './sdk'

/** Tell the live voice what this view shows (`naru.setContext`): the label
 *  and detail the pages used to publish through `useLiveContext`. A field with
 *  no value is left out. */
export function useViewContext(label: string | null, detail: string | null): void {
  useEffect(() => {
    const ctx: { label?: string; detail?: string } = {}
    if (label !== null) ctx.label = label
    if (detail !== null) ctx.detail = detail
    naru()
      .ready.then((sdk) => sdk.setContext(ctx))
      .catch(() => {})
  }, [label, detail])
}
