import type { InboxKind } from './types/InboxKind'

/**
 * How the Inbox shows what an item is *for* (mesa task 846, reshaped by naru
 * task 3118).
 *
 * The inbox is the live agent's: a **change request** asks for work (the
 * default), an **alert** is something that needs attention, a **question** is
 * one the agent put to the person (it is answered with `naru ask answer`), and
 * **external** is something that arrived from outside Naru. The list mixes
 * them, so each row is tinted by kind — a colour is what makes the split
 * legible at a glance in a queue you scroll.
 *
 * The mapping lives here rather than inline in `InboxView` for the reason every
 * other pure module in this folder exists: a class name built from a value is
 * exactly the kind of expression that silently produces `inbox-kind-undefined`
 * for a value nobody thought about, and a test is cheaper than noticing the
 * tint is missing.
 */

/** The four kinds and their wording, in the order the filter row shows them. */
export const INBOX_KINDS: readonly { kind: InboxKind; label: string }[] = [
  { kind: 'change-request', label: 'change request' },
  { kind: 'alert', label: 'alert' },
  { kind: 'question', label: 'question' },
  { kind: 'external', label: 'external' },
]

/** Human wording for one kind, for the row's meta line. */
export function inboxKindLabel(kind: InboxKind): string {
  return INBOX_KINDS.find((k) => k.kind === kind)?.label ?? kind
}

/**
 * The tint class for one row. One class per kind — the colours themselves live
 * in `App.css`, so light and dark are its problem, not this module's.
 *
 * The label above rides in the meta line as well: a tint alone is not something
 * every reader can see, and the kinds are seconds of the reader's attention apart
 * (work being asked for, a warning, a question, a message from outside).
 */
export function inboxKindClass(kind: InboxKind): string {
  return `inbox-kind-${kind}`
}

/**
 * The items of one kind, or all of them for `null` (the filter row's "All").
 * Order is kept. Page state only: it slices the list the page already polls.
 */
export function filterByKind<T extends { kind: InboxKind }>(
  items: readonly T[],
  kind: InboxKind | null,
): T[] {
  return kind === null ? [...items] : items.filter((i) => i.kind === kind)
}
