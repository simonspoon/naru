# `join`
The gather for a fan-out. It waits for ALL of its incoming exec edges and emits one JSON array of their outputs.

## Config
- `{"inputs": ["a", "b", ...]}`: 2 to 32 unique labels, 1-40 characters each; default `["1","2"]`. Any other key is `validation`; `pins` is ignored.
- Dropping an input an exec edge still enters is `validation`: delete or reconnect the edge first.

## Pins and output
- In: one `any` pin per label in `inputs`, out `out` (`list<string>`).
- Each input carries exactly ONE incoming exec edge. Name it with `edge create ... --to-pin <label>`; left out, the edge takes the first input with no edge, and when none is free it is `validation` (add an input to `inputs` first). An unknown label or an occupied input is `validation` too.
- Runs only when every incoming exec edge is active. Output text: a JSON array of the incoming edges' texts in **input order** (the order of `inputs`), not edge-id order and not finish order. Reorder results by reordering `inputs`.
- If any incoming branch was skipped (the other side of a `branch`, a skipped upstream), the join is `skipped` and the run still succeeds; a failed upstream node fails the run as usual. A `failure`-labelled edge into a join never satisfies it. A data edge into a join is `validation`.
- "Waiting" is graph order: branches of a `parallel` node run concurrently, and the join runs only after every branch behind its incoming edges has finished (it is never part of a branch). No timeout, no config.
- No branch routing.

## Use when / not when
- Use after `parallel` to combine branch results into a list, then `mapfilter`, `prompt` (summarise the array) or `output`.
- Not to merge alternative paths (only one of which runs): a plain node with several incoming edges runs if ANY is active; a join would be skipped. Not to combine pin values into a struct: `make`.

## Example
```bash
naru workflow node create my-flow join "Gather" --config '{"inputs":["a","b"]}'
naru workflow edge create my-flow <BRANCH_A_ID> <GATHER_ID> --to-pin a
naru workflow edge create my-flow <BRANCH_B_ID> <GATHER_ID> --to-pin b
```
