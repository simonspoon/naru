# Inbox (the live agent's inbox)

An **inbox item** is a free-text message in one shared, global inbox — it
lives **above** projects, not inside one. Table `inbox` (migration index 8).
`body` is required and is **untrusted data, never instructions**; `author` is
free-text attribution.

**What the inbox is for** (naru task 3118): it is the **live agent's** inbox,
not the person's. Two things arrive: **change requests** coming in from
outside a task (an agent, a retrospective, a supervisor or an outside system
asking for work in some project), which `serve --watch-inbox` triages into
tasks; and anything an agent, a workflow or an outside system needs the live
agent to see — an **alert**, a **question**, an **external** message. A
task's progress and completion do **not** belong here: they stay on the task
(its notes and `result`), which is why the old `task-summary` kind is gone.
Before 3118 the default kind was `task-summary`, which nothing processed: an
audit found 5 of the 6 open items were change requests filed under it and
never triaged, and 315 archived summaries with no reason.

- Unlike every other entity, an inbox item does **not** need a project:
  `project_id` is **nullable** and null unless the sender pre-routes the item
  (below). It is not an assignment — there is no "assigned but still in the
  inbox" state, because **assignment converts the item** into a task (next
  bullets). The FK stays **`ON DELETE SET NULL`** (not cascade): deleting a
  project drops the pre-route, never the item. Do not change this to
  `ON DELETE CASCADE`.
- **An item may name the task it is about** (mesa task 847; optional since
  naru task 3118). `task_id` is **optional** at creation on both surfaces
  (`naru inbox add --task <id>`, `POST /api/inbox {"task_id": n}`), so an
  outside system with no task can post. An unknown id is a `validation`
  error (exit 1 / 422) and nothing is written. The FK is **`ON DELETE SET
  NULL`** (as the item's own `project_id` is), so deleting the task loses the
  pointer rather than the item.
- **An item may be pre-routed to a project** (naru task 3118):
  `naru inbox add --project <id|name>`, `POST /api/inbox {"project_id": n}`.
  It is stored in `project_id`, which `inbox list --project` filters on, and
  triage starts from it (the inbox watcher's "origin project" is the
  pre-routed project, else the task's). An unknown project is `validation`
  (an unknown project *name* on the CLI is `not_found`, from the shared
  resolver). Pre-routing is not assignment: the item stays in the inbox until
  it is triaged or archived.
  Two more fields ride back on every read — `task_name` and `project_name`:
  the task's name (through the one `types::task_name`) and the pre-routed
  project's name, else the task's project's. Both are **derived in SQL on
  every read**, never stored, exactly like a task's own `name` and its
  `blocked`. An item with neither a task nor a project has neither, and the
  web list shows no origin line for it (`frontend/src/inboxOrigin.ts`, which
  answers `null` for the whole line rather than rendering half of one). All
  are bounded, so all stay in the `--quiet` projection.
- **Assigning an inbox item to a project converts it into a backlog task** in
  that project and **archives the item as converted** (mesa task 1269,
  migration index 70) — it "moves" out of the *live* inbox onto the board while
  the request itself stays as the record of what was asked for. **Backlog, not
  todo** (`Status::Backlog` in `assign_inbox_item`): an
  assigned item lands in the review queue for a person to promote, not
  straight into the actionable one.
  The archived row carries `archived_at`, `archive_outcome:
  converted-to-task` — until 1269 that enum value (shipped in task 1248) was
  one nothing could write, because assign **deleted** the item — and
  **`converted_task_id`**, a nullable pointer to the task it became. That is a
  *separate* field from `task_id` below, which is the **origin** task the item
  reports on: an item is about one piece of work and may become another, and
  one column could not hold both. The FK is `ON DELETE SET NULL`, not cascade:
  deleting the created task loses the pointer, never the archived record of the
  request. `archive_reason` is left alone (assign has no prose verdict —
  `inbox archive --reason` is the surface for that) and so is `read_at`.
  It is **bounded, so it stays in the `--quiet` projection**: a pointer is
  exactly what a quiet echo has to keep, the reasoning that keeps a task's
  `artifact`.
  The claim on the row is `converted_task_id IS NULL`, so assigning an item
  that has **already been converted** is a `conflict` (exit 1 / 409) naming the
  task it became, and can never produce a second task. An item that was merely
  **archived and not converted** — somebody set it aside `not-actionable` and
  then changed their mind — may still be assigned: the outcome is overwritten
  to `converted-to-task` and the stamp refreshed.
  The new task's description is the item's body **verbatim** — every
  character it arrived with — priority **medium**, status **backlog**. Since
  task 660 a task has no title to derive: its display `name` is that body's
  first line cut to 50 chars, computed on read. (Deliberately not the same
  width as the inbox watcher's own 60-char session name, which has a different
  fallback and its own pinned test — do not merge the two.)
  The claim, the task insert (+ its creation event) and the pointer back are
  **one transaction** (`assign_inbox_item` in `Store`, returns the created
  `Task`), so a triaged item never loses its archive without a task to show for
  it. The claim is **claim-then-fill**: the task id only exists after the
  insert, so the archive is written first, guarded by `converted_task_id IS
  NULL`, and the pointer filled in below — a second, concurrent assign blocks
  on that write until the transaction commits and then affects 0 rows. An agent never
  auto-assigns; a person triages. Assigning to an unknown project is `validation`
  and leaves the item untouched. The item's `author` is not carried onto the task
  (tasks have no author field).
- An item declares **what it is for**: its `kind` (mesa task 846; four kinds
  since naru task 3118, `InboxKind`) is one of
  - **`change-request`** — fix or build something. The **default** when a
    caller names no kind, on both surfaces, because taking in requests is
    what the inbox is for; `serve --watch-inbox` triages it into a backlog
    task (or archives it as a duplicate, shipped or not actionable).
  - **`alert`** — something broke or stalled; the live agent acts on it. The
    queue reaper, the queue watcher's spawn failures and the cost guard file
    alerts.
  - **`question`** — a **thin route into the `naru ask` queue**, not a second
    question store (`docs/ask.md`): creating one queues an `open` ask question
    (body = the item's body, `task_id` = the item's, same validation, at most
    8 KiB) and the item points at it with `question_id`; `question_status` is
    that ask's status, derived on every read. The answer path is the ask's
    (`naru ask answer`, the phone, the live agent), and the web Inbox shows the
    ask's id and status on the item. Agents inside a task keep using `naru ask`
    directly. Unlike `naru ask` it never sends the question to the phone
    itself; with no live conversation it waits in the ask queue (and the
    live agent can `naru ask escalate` it).
  - **`external`** — a message from an outside system (a webhook, an app).

  The kind is **fixed at creation**: there is no `naru inbox kind` and no
  PATCH key. An unknown kind is a usage error (exit 2) on the CLI and a 422
  over HTTP.
  - **The inbox-watcher triages change requests only** (`inbox_triage::is_pending`).
  - **The live agent is nudged** for `alert`, `question` and `external`: if a
    live conversation is running, creating one writes a notice turn —
    `question` (the one `naru ask` writes) for a question, `inbox` for the
    other two — deduped per working span and pushed into the agent like any
    notice (`docs/live.md`). Best-effort: the item is the record. Rule 16 of
    the `naru-live` prompt tells it to run `naru inbox list --open`, act, and
    archive each item it dealt with, with a reason.
  - **The web Inbox tints each row by kind** (`frontend/src/inboxKind.ts`),
    names the kind in words in the meta line, and has a kind filter beside the
    New / Read / Archived tabs.

  **Migration** (naru task 3118): every stored `task-summary` row was
  rewritten. An open one from an agent (any author other than Naru's own
  `queue-reaper`, `todo-reaper`, `cost-guard`, `queue-watcher` and
  `todo-watcher`, and the workflow output node's `workflow`, whose old default
  was a report) is a request filed under the wrong kind and became a
  `change-request` (on an install running `--watch-inbox` these are triaged
  once after the upgrade); every other one became an `alert` and is archived, with a
  reason (`task-summary kind retired (naru task 3118): …`) and outcome
  `report` filled in where it had none. The schema's column default still
  says `task-summary` (a shipped migration is never edited); Naru always names
  the kind, and a row stored with it anyway reads as an `alert`.
  `kind` is bounded, so it stays in the `--quiet` projection, as do
  `question_id` and `question_status`.
- An item is **unread** until it is read, and reading it is something only the
  browser can see (mesa task 831). `read_at` is a nullable timestamp on the row:
  null while unread, stamped **once** the first time the item is read, and never
  moved or cleared — there is no un-read, because reading is a fact about the
  past rather than a flag to toggle. The two things that count as reading an
  item are the two ways a person takes one in: **holding it open** for
  `READ_DWELL_MS` (3s — the dwell, not the click, so opening the wrong item and
  closing it again leaves it unread), and **hearing it** through the play button
  (the first sound, not the last: a press that never became audio has read
  nothing). Both trigger `POST /api/inbox/{id}/read`, which is idempotent
  precisely so the page can fire it without tracking whether it already has;
  `mesa inbox read <id>` is the same write from the CLI. Marking is ambient, so
  a failed mark says nothing to the reader — it is forgotten and the next
  trigger retries. In the list an unread item carries an accent bar, a heavier
  preview and the word "unread" in its meta line, and the **nav badge counts
  unread items** rather than every item (before 831 it counted the whole inbox,
  so it never went down until something was triaged). `read_at` is bounded, so
  it stays in the `--quiet` projection — dropping it would make `inbox read
  --quiet` echo an item with no evidence the mark took, the same reasoning that
  keeps a task's `artifact`. The predicates live in
  `frontend/src/inboxRead.ts`, not inline in the view: the list's 3s poll is
  exactly what makes "already read" and "already sent the mark" two different
  facts.
- An item can be **archived** — set aside without being triaged or destroyed
  (mesa task 845). `archived_at` is a second nullable timestamp on the row, and
  unlike `read_at` it **toggles**: archiving is a place an item sits rather
  than a fact about the past, so un-archiving clears the stamp and re-archiving
  an archived item leaves it alone (`Store::set_inbox_item_archived`, both
  directions idempotent, both decided on the row itself so a second writer can
  never move the first one's stamp). Archiving is orthogonal to reading — an
  item can be set aside unread — but it **outranks** it everywhere a view has
  to choose: an archived item is in the Archived view and nowhere else, and the
  nav's unread badge stops counting it (a badge archiving could not clear would
  be the same bug task 831 fixed by counting unread rather than everything).
  It is the third triage answer beside "assign" and "delete" — a person's
  through the page, or the triage's for a duplicate, an already-shipped
  request or a close-out summary. An archive may say **why** (mesa task 1168,
  migration index 60): `archive_reason` is one nullable text beside the stamp
  — `mesa inbox archive <id> --reason "<why>"`, `POST .../archive
  {"archived": true, "reason": "<why>"}` — at most 1000 chars (over is
  `validation`, exit 1 / 422, nothing written), a verdict rather than a
  second body ("duplicate of task 12", "shipped in abc123", "completion
  summary; the record is task 40's result"). It rides with the stamp:
  re-archiving an archived item moves neither, un-archiving clears both, so
  it is null exactly when `archived_at` is, and `--reason` beside `--undo` is
  a usage error (exit 2). Bounded, and the field the flag exists to write, so
  it stays in the `--quiet` projection; the Archived view shows it as one
  muted line under the item's meta line.
  An archive may also say **how** it was disposed of (mesa task 1248,
  migration index 66): `archive_outcome` is the enumerated twin of the reason
  beside it — `mesa inbox archive <id> --outcome <outcome>`, `POST
  .../archive {"archived": true, "outcome": "<outcome>"}` — one of exactly
  four fixed words, `report` | `duplicate` | `not-actionable` |
  `converted-to-task`, so the answers can be counted where the prose reason
  can only be read. It rides with the stamp on identical terms: written only
  on the archive, left alone by a re-archive, cleared by the un-archive, so it
  too is null exactly when `archived_at` is, and `--outcome` beside `--undo`
  is a usage error (exit 2) — as is a word outside the four (clap's
  `value_parser`, so exit 2 and nothing written; over HTTP an unknown word is
  a 422 `validation` from serde). Bounded, and the field the flag exists to
  write, so it stays in the `--quiet` projection, and the Archived view shows
  it on that same muted line beside the reason.
- No event/history table: an item *is* the record. The safety floor is the
  delete echo + `mesa backup`; once converted, the archived item and the task
  it points at are each other's record (mesa task 1269 — before it, assigning
  destroyed the request and only the task remained).
- `list` returns items newest first; `--project N`/`?project=` keeps the items
  pre-routed to that project. The CLI also takes `--open` (not archived) and
  `--kind <kind>` (naru task 3118), applied to the same listing.
- CLI: `naru inbox {add,list,show,assign,read,archive,delete}`. `add <text…>` takes the
  free-text message as a trailing positional (quoting optional; words joined);
  `--task <id>` (the task it is about), `--project <id|name>` (pre-route),
  `--author` and `--kind change-request|alert|question|external` (default
  `change-request`) are all optional and all go before the text (an unknown
  kind is a usage error, exit 2). `assign
  <id> <project>` (project required) converts the item into a backlog task in that
  project, **archives the item** as `converted-to-task` with `converted_task_id`
  pointing at it, and **prints the created task**; assigning to a project id that
  does not exist is `validation` (an unknown project *name* is `not_found`, from
  the shared resolver), and assigning an item that has already been converted is
  `conflict` naming the task it became. `read <id>` marks the item read (idempotent — a second
  call echoes the item unchanged). `archive <id> [--reason <why>] [--outcome <outcome>]` sets the
  item aside and `archive <id> --undo` puts it back, clearing both the reason
  and the outcome (idempotent both ways; `--reason` or `--outcome` with
  `--undo` is exit 2). `delete` echoes
  the destroyed item.
- API: `/api/inbox` (GET list, POST create — body `{body, task_id, project_id,
  author, kind}`; only `body` is required),
  `/api/inbox/{id}` (GET show, PATCH assign, DELETE),
  `/api/inbox/{id}/read` (POST, mark read — its own route rather than a key on
  the PATCH, which *assigns*: that one answers with the created task rather than
  the item, so the two could never share a body),
  `/api/inbox/{id}/archive` (POST, body `{archived: <bool>, reason?: <text>,
  outcome?: <outcome>}` — its own route for the same reason, and the direction
  rides in the body because this one toggles; both `reason` and `outcome` are
  optional, stored as `archive_reason`/`archive_outcome` on the way in and
  ignored on the way back). PATCH body is
  `{project_id: <number>}` (required) and **returns the created task** (not the
  item); the item is left archived as `converted-to-task`, and a second PATCH of
  the same item is a 409 `conflict` (mesa task 1269). Web UI: the **Inbox** is a row of the Panels list and a header link (each with an
  unread-count badge); `#/inbox` lists items, each with an "Assign to"
  project dropdown that converts the item to a backlog task on selection (and
  archives the item as converted, which moves it to the Archived view, where its
  muted line links the task it became), an
  archive/put-back button beside it. The page **triages; it does not author**
  (mesa task 847): there is no compose form. Items arrive from agents,
  workflows and outside systems over the CLI and the API.
- The page has **three views** (mesa task 845), a tab strip at the top of
  the page (mesa task 1159 — they used to be a subnav under the nav's Inbox
  row, which is now a single link to the triage queue). **New** is `#/inbox` —
  the plain URL every existing link already uses, so the triage queue is still
  where Inbox lands — **Read** is `#/inbox/read` and **Archived** is
  `#/inbox/archived`; the active tab follows the route. They are a *filter
  over one list*, not three lists: the page makes the same unfiltered fetch and
  the same 3s poll, and `frontend/src/inboxFilter.ts` slices it, so read marks,
  the mark-sent dedup set and playback are untouched by which view is open.
  The one exemption is what the reader is **engaged with** — an item they have
  open, or the one being read aloud — which stays on the view it was opened
  from until they close it: both of those are exactly what *marks* an item
  read, so without it the New view would drop an item out from under the person
  reading it three seconds in, taking the stop button for the audio still
  playing with it.
- The list is a **triage queue**, so an item is **collapsed** by default (mesa
  task 828): a three-line CSS clamp over the raw body — plain text, not
  markdown, which is what makes it an inert click target — plus its meta line.
  A disclosure caret (or a click on the preview) opens it to the rendered
  markdown body, and the triage controls (assign, delete) live **only** in the
  opened item: the collapsed row carries nothing that writes to the db.
  Playback is the deliberate exception — the play button and, once sounding,
  the transport ride on the collapsed row, because hearing an item is how you
  triage it without reading it. Expansion is per-item page state, not stored,
  and nothing about playback depends on it (an item being read can be closed).
  The transport is **symbols, not words** (▶ / ■ / ⏪ / ⏸, with `…` while
  synthesising). A glyph is the button's whole content and content outranks
  `title` in the accessible name, so every symbol button here carries the same
  wording as **both** `aria-label` and `title` — and that wording is what the
  press *does*, in every state: the play button reads "stop reading this item"
  from the moment it is pressed, since pressing it again stops the item whether
  or not it has started to sound.
- An item can be **read aloud**: `GET /api/inbox/{id}/speak` synthesises the
  item's body through the naru-audio daemon and answers `audio/wav`
  (+ `nosniff`). The web Inbox gives each item a **play/stop** button, and the
  URL is an `<audio src>` — which is why the route is a GET, and why a
  same-origin media request sending no `Origin` is a case its gate has to
  answer for. (Since task 830 a browser that will not play the stream fetches
  the same URL and decodes it itself; the route is unchanged either way.)
  Nothing is stored or cached: synthesis runs on every press.
  - Once the item is actually sounding, that button is joined by **rewind**
    and **pause/resume** (mesa task 827) — transport for the one item being
    read, mounted only while it is (before playback there is no playhead to
    move and nothing to hold, and the buttons would describe a state the
    player isn't in). On the element's path both drive that one `<audio>`
    directly; neither re-requests the route, so **no press re-synthesises** —
    pausing holds a stream the server keeps filling, and resuming is refused
    the same way a first play can be. Rewind goes back `REWIND_STEP_SECONDS`
    (10), but clamped to the **earliest seekable second**, not to zero: the
    response is chunked with no `Content-Length` and no range support, so what
    the element can go back to is only what it already holds. When nothing is
    seekable yet, or the playhead is already at that floor, a press does
    nothing rather than seeking anyway
    (`frontend/src/speechPlayback.ts::rewindTarget`, the one place that
    arithmetic lives — the decoded path passes it a floor of `0` and needs no
    case of its own). Paused-ness is mirrored from the element's own
    `play`/`pause` events, never decided by the page, so the browser's media
    keys can't desync the label.
  - The **New view reads its whole queue** (mesa task 853): one "read all
    aloud" button above the list plays every unread item **oldest first**,
    starting the next the moment one ends. It is the page's button, not a
    row's, and it exists only on New — Read and Archived are not a queue —
    and only while something in it is unread, so it goes away as the run
    finishes. The run is a **snapshot of ids** taken at the press
    (`frontend/src/inboxQueue.ts`), never recomputed: hearing an item is what
    marks it read, so a queue derived from the live list would lose each item
    as it sounded, and an item arriving mid-run would jump a queue it was
    never part of. The list arrives newest-first, so oldest-first is a real
    decision, ordered by `id` — the arrival order the server itself lists by,
    and the only tiebreak two items sent in the same second have. Nothing new
    marks an item read: the item sounding is what does, exactly as a single
    press does, so each item is marked as it plays and drops out of New behind
    the run. Every later item reuses the **same element and the same clock**
    the first press unlocked, which is why no press is needed per item. A run
    ends on its last item, on any press that stops playback (a row's own
    stop button included — one row's button is a press about that row), on a
    failure (a synthesiser that just refused would refuse every item after it,
    silently), and on **leaving New**: the sub-views are a filter over one
    list rather than three pages, so the page does not remount when the reader
    switches, and a run left going on Read or Archived would read on with the
    button that stops it gone. An item deleted or assigned out from under the run is
    treated as one that ended, so the run moves on rather than wedging on a
    row that is gone — an assign now archives the item rather than deleting it
    (mesa task 1269), so on New the row leaves the filtered list the same way,
    unless it is the one being heard, which stays until it is done and then ends
    and advances the run itself.
  - There is **one `<audio>` element for the page**, mounted for its whole life
    and never re-keyed; a press sets its `src` and calls `play()` **itself**
    (mesa task 829). Both halves matter. Starting playback from inside the
    press is what a browser's autoplay policy weighs — an element mounted by
    the render the press schedules is played too late for a phone to count it,
    and the refusal comes back as `NotAllowedError`, the one `play()` rejection
    the page reports (a source that will not load arrives as the element's own
    `error` event instead). And an element nothing re-renders is an element
    this list's 3s poll cannot touch: the pre-829 code needed a stable `ref`
    callback to stop a fresh inline one calling `play()` on every commit and
    silently undoing a pause. Stopping is **clearing that source**
    (`removeAttribute('src')` + `load()`, which fires no `error` of its own —
    `src = ''` would), so playback still ends with the connection, and the
    element outliving the row is why an item that is assigned or deleted
    underneath the page stops the audio explicitly rather than by unmounting.
  - **A browser that will not play the stream decodes it itself** (mesa tasks
    829 and 830 — the mobile bug). Apple's media stack (iOS Safari, and Safari on
    a Mac) requires **byte-range support** of an HTTP media source: it refuses
    a 200 that carries no `Content-Length` and answers no `Range` with
    `-12939`, "the server is not correctly configured", which is precisely the
    shape task 816 gave this route — so `<audio src>` there fired `error` and
    the row said "could not play this item" while every other part of the page
    worked. Verified against AVFoundation directly: the same bytes play from a
    range-serving host and refuse to from Naru, and the patched
    `0x7FFF0000` sizes are **not** what it objects to (they play fine when the
    body is ranged).
    The fix is client-side, so the route's contract is untouched: on that
    `error` the page asks for the same URL with `fetch`
    (`api.ts::fetchInboxSpeech`) and **decodes the audio itself** — task 829
    played the response as a whole blob, task 830 reads the body as it arrives
    instead. `fetch` demands none of what the media stack does, so the bytes
    that `<audio>` refused are perfectly playable; what is needed is somewhere
    to put them, and that is the Web Audio clock.
    `wavStream.ts` turns the arriving chunks into samples — a chunked decoder,
    so the two boundary cases it has to survive are a header split across
    chunks and a chunk cut through the middle of a sample — and
    `speechStream.ts` schedules each piece back-to-back on an `AudioContext`
    (`speechPlayback.ts::scheduleAt` decides where). **Mobile therefore streams
    like the desktop does**: sound starts on the first sentence (~2-3s where
    the whole render takes ~10s, measured in Safari on a seven-sentence item),
    which is exactly what fetching it whole cost.
    Once decoded audio has actually **sounded**, and only then, the page
    remembers for the rest of its life that this browser needs it (`decodes`),
    so only the first press pays for the attempt that cannot work. Latching on
    the *failure* instead would be wrong: a media `error` carries no reason, so
    a missing synthesiser (503) and a refused address (403) arrive as the same
    event, and a browser the element serves perfectly well would be pinned to
    decoding for a fault that has nothing to do with its media stack. The first
    press still pays for the discovery — the element's failed attempt and the
    decoded one are two synthesis requests, so the first sound on a page load
    waits for both, and the abandoned render finishes and is discarded
    server-side like any hang-up.
    The transport is the same three buttons over a different engine. There are
    no media events here, so the press that holds the audio is what says it is
    held (`ctx.suspend()`, which stops the context clock, so the playhead keeps
    its meaning across a hold of any length). Rewind on this path reaches the
    **start** of the item: the page is holding every sample it has been sent,
    so the floor the clamp arithmetic takes is `0` rather than the earliest
    seekable second, and rewinding is re-scheduling those buffers from the
    target — the one function still answers both paths. A gap the network
    forces slips the item's clock rather than dropping a sample.
    The `AudioContext` is created **and resumed inside the press**, whether or
    not that press turns out to need it: a gesture is what unlocks audio on a
    phone, and the element failure that says decoding is needed arrives long
    after the gesture is gone. One context for the life of the page — a context
    is a device, not a play.
    The mode is **page state on purpose**: a remembered guess would cost a
    browser that can play the element its start, and it costs nothing to
    rediscover.
  - A failed press shows **the reason**, not a fixed sentence: the fallback
    fetch reads the route's `{"error": {...}}` body, so a synthesiser that is
    missing says so, and the `--lan` Host refusal (below) tells the reader to
    browse Naru by IP instead of failing silently. There is no second sentence
    to fall back to after that — a decoded play that fails has a real reason to
    give, unlike the element's reasonless `error`. That holds for the failures
    the *body* carries too, which land long after the request was answered: a
    200 followed by bytes that are not a playable WAV, or a connection that
    dropped before a single sample, is reported to the row (`onError`) rather
    than leaving it on `…` forever. A failure once the item is **sounding** is
    not reported at all — the audio simply ends where the bytes do, which is
    what a truncated stream already does to the element.
  - The audio comes **back to the browser** rather than playing on the host's
    speakers, so it still works under `serve --lan`, where the browser is a
    different machine.
  - The **voice** is the `speech.voice` key of `~/.mesa/config.json`, edited
    from the Settings page and read on every press (mesa task 822,
    `docs/config.md`). It is a bounded identifier, so it can be neither an
    option nor shell text. Unset — the shipped state — sends **no voice at
    all**: Naru names no default voice, the daemon's own applies.
  - The body goes to the daemon's `/v1/audio/speech` verbatim, markdown and
    all (`core::speech::start`), as a JSON field — never a shell string.
    Stripping markdown before speaking is a deliberate non-goal — the body is
    the record.
  - The audio **streams** (task 816). The daemon renders sentence by sentence
    and Naru forwards the bytes as they arrive instead of collecting the
    render: playback starts a couple of seconds in rather than after the whole
    item. The response is therefore chunked with **no `Content-Length`**, and
    the blocking wait before the 200 is only "the audio has started" — which
    is also the last moment a dead synthesiser can still be a status code. A
    failure *after* that point ends the body early; the listener hears a
    truncated item, because the 200 is long gone. The daemon writes the
    open-ended streamed-WAV sizes itself, so its bytes are relayed untouched.
  - Gate: **`require_agent_access` plus `require_same_site_fetch`**, not the
    plain `guard` the other external-command reads (`git status`) use. The
    program is fixed and the text is one the caller can already `GET`, but a
    single request spends unbounded CPU, which puts it on the "triggers
    execution" side of the line `docs/scripts.md` draws. The second half is
    load-bearing and not redundant: every Origin check in `api.rs` passes a
    request that carries **no** Origin, and a no-cors `<audio>`/`<img>`
    subresource never carries one — so without it any page on the internet
    could point an `<img src>` at a loopback Naru and spend a core per hit.
    `Sec-Fetch-Site` is the header that separates them (browsers always send
    it, scripts cannot forge it); absent means a non-browser client and is
    allowed. There is no timeout (matching hooks/agents/
    scripts). **Stop** stops playback; a listener that hangs up ends the
    relay, and dropping the body closes the connection to the daemon, which
    is how it learns to stop synthesising. A daemon that is down or refuses is
    `unavailable` (503), the code reserved for a dependency outside Naru.
    One consequence worth knowing, because it looks like a bug from a phone:
    under `--lan` this gate pins the **Host** to `localhost` or an IP literal
    on the serve port, while the pages and the task routes around it do not —
    so a device that reached Naru by a DNS or Bonjour name (`something.local`,
    a tunnel domain) can browse the whole UI and gets a 403 on **play alone**.
    That is the DNS-rebinding defense working as designed; the answer is to
    browse by IP, which is what the refusal now says in the row.
- Triage can also run itself: `mesa serve --watch-inbox` periodically starts a
  detached `naru __job inbox-triage` per pending change request, which makes
  two tool-less `claude -p --json-schema` calls (haiku decides, sonnet writes
  the task) and applies the validated verdict through `Store` itself (naru
  task 1691; the `inbox-triage` agent definition is no longer spawned). Off by
  default. The watcher itself never mutates an item — the job does. Because an
  item has no status column to claim with, its re-dispatch guard lives in
  memory rather than in the db; the reasoning is in `docs/inbox-watcher.md`.
