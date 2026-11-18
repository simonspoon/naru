# Parallel: fork with `parallel`, gather with `join`

`parallel` passes its input to each of its labelled outputs and runs the branches **concurrently**. `join` collects the outputs of all its incoming edges, one per input pin. `join` takes `{"inputs": ["a", "b", ...]}` (2 to 32 unique labels, default `["1","2"]`; any other key is `validation`); `parallel` takes `{"outputs": ["a", "b", ...]}` (2 to 32 unique labels, default `["1","2"]`).

- **An exec output carries one edge.** The only way to start two nodes from the same input is a `parallel` node: wire each branch with `edge create <parallel> <node> --branch <label>`. A second plain edge from one node's output is `validation` ("add a parallel node to fan out"). A `branch`/`decide`/`switch` label is one output too: to run several nodes on one label, send that label into a `parallel` node. Data edges are never counted: any number may leave one pin.
- **Branches really overlap in time** (separate threads, one per label). A node only joins a branch if nothing outside it feeds it; a `join`, or any node that reads from two branches, runs after the fan-out finishes. A node that must wait for a branch simply sits downstream of it.
- A `join` runs **only when every incoming exec edge is active** and then outputs a JSON array of the incoming outputs in **input order** (the order of its `inputs`, not edge id or finish time; pin `out: list<string>`). Each input carries one exec edge: name it with `--to-pin <label>` (omitted, the edge takes the first free input; no free input, an occupied one or an unknown label is `validation`). If any incoming branch was skipped (a branch's other verdict, a sibling's failure stopping it) the join is `skipped` and the run still succeeds.
- A node failing inside a branch (with no `failure` edge of its own) ends that branch and stops the others at their next node; the `parallel` node fails with `branch "<label>": node N (title) failed: <message>`. Wire a `failure` edge from the `parallel` node to handle it (the run goes on with the join skipped); otherwise the run fails. A `failure` edge into a `join` never satisfies it.
- A join's inputs take exec edges only: a data edge into a join is `validation`.
- Each element of the joined array is a **string**: a branch that output JSON appears as an escaped string inside the array (see the example). Parse it downstream with `parse-json` if you need the structure.
- Downstream of a `join` use `mapfilter`/`foreach` to walk the gathered list, or a prompt/`output` to consume it as text.
- A branch that should skip the join and merge later (like an extra step feeding the node after the join) is fine: that later node runs after both.

Typical shape: trigger -> parallel -> (read A, read B) -> join -> decide/branch -> action. For "read tasks and also check a URL, then decide", the two readers are a `cli` (`naru task list ...`) and an `http` node; the join feeds the branch.

## Worked example

Two mapfilter branches run side by side from one fork; the join gathers both. Offline.

```bash
node() { naru workflow node create "$@" | jq -r .id; }
naru workflow create fan >/dev/null
T=$(node fan trigger Start --config '{"mode":"manual"}')
P=$(node fan parallel Fork --config '{"outputs":["a","b"]}')
A=$(node fan mapfilter "Branch A" --config '{"mode":"map","expr":"a:{item}"}')
B=$(node fan mapfilter "Branch B" --config '{"mode":"map","expr":"b:{item}"}')
J=$(node fan join Gather --config '{"inputs":["a","b"]}')
O=$(node fan output "Log both" --config '{"target":"log","log":"fan"}')
naru workflow edge create fan $T $P >/dev/null
naru workflow edge create fan $P $A --branch a >/dev/null
naru workflow edge create fan $P $B --branch b >/dev/null
naru workflow edge create fan $A $J --to-pin a >/dev/null
naru workflow edge create fan $B $J --to-pin b >/dev/null
naru workflow edge create fan $J $O >/dev/null
naru workflow run fan --input $'x\ny' | jq -r .status
```
