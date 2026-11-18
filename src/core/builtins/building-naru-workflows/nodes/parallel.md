# `parallel`
The only way to fan out. It passes its input through unchanged to each of its labelled outputs, and the branches behind them **run at the same time**. Pair with `join` to gather.

## Config
- `{"outputs": ["lint", "test", "build"]}`: 2 to 32 unique labels, each 1 to 40 characters, none of them `failure`. Omitted or empty is stored as `["1", "2"]`. Any other key is `validation`; `pins` is ignored.

## Edges
- Every exec edge leaving it needs `--branch <label>` (one of its outputs) or `--branch failure`. A missing or unknown label is `validation`. One edge per label: **an exec output carries one edge**, so a second edge on a label is `validation` too (route it through another `parallel`).
- Changing `outputs` while an edge still uses a dropped label is refused: delete or relabel the edge first.

## Pins and output
- In `in` (`any`), out `out` (`any`). Output text = input, unchanged; a data edge from `out` works as from any node.
- A branch is the chain of nodes that only that label reaches. Nodes that several branches merge into (a `join`, a node reading from two branches) and everything after them run once the fan-out is done, in the normal order. A nested `parallel` inside a branch fans out again.
- A failure inside a branch ends that branch, stops the siblings at their next node (a node already running finishes), and fails the `parallel` node with `branch "<label>": node N (title) failed: <message>`. Wire the `parallel` node's own `failure` edge to handle it (the run goes on, the join is skipped); unwired, the run fails. A node in a branch with its own `failure` edge is handled inside the branch as usual.
- The steps of concurrent nodes are listed in the order they started; the `parallel` step stays `running` until every branch is done.

## Use when / not when
- Use when several independent steps should start from the same input and run together (a `prompt` summary plus a `cli` check), usually ending in a `join`.
- It is required whenever one output feeds more than one node: there is no other fan-out. Not for choosing among branches (`branch`/`switch`/`decide`); not for a per-item list (`foreach`).

## Example
```bash
naru workflow node create my-flow parallel "Fan out" --config '{"outputs":["lint","test"]}'
naru workflow edge create my-flow <TRIGGER_ID> <FAN_ID>
naru workflow edge create my-flow <FAN_ID> <LINT_ID> --branch lint
naru workflow edge create my-flow <FAN_ID> <TEST_ID> --branch test
```
