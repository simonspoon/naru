import { describe, expect, it } from 'vitest'
import type { WorkflowNode } from './types/WorkflowNode'
import type { WorkflowType } from './types/WorkflowType'
import {
  edgeHandles,
  execCarries,
  INPUT_TAKEN_MESSAGE,
  execOutputTaken,
  joinInHandleId,
  joinInputOfHandle,
  joinInputTaken,
  mixedWireReason,
  wireKind,
  pinColorVar,
  pinType,
  pinsConfig,
  pinsOf,
  refusalReason,
  shapePlan,
  typeUsages,
  typesMatch,
  validateTypeDraft,
} from './workflowTypes'

const review: WorkflowType = {
  name: 'Review',
  fields: [
    { name: 'score', ty: 'number' },
    { name: 'ok', ty: 'bool' },
  ],
}
const types = [review]

function node(id: number, kind: WorkflowNode['kind'], config: Record<string, unknown>, title = `n${id}`): WorkflowNode {
  return { id, workflow_id: 1, kind, title, config, x: 0, y: 0, created_at: '', updated_at: '', pins: { in: [], out: [] } }
}

describe('typesMatch', () => {
  it('any matches everything, otherwise equal', () => {
    expect(typesMatch('any', 'number')).toBe(true)
    expect(typesMatch('Review', 'any')).toBe(true)
    expect(typesMatch('Review', 'Review')).toBe(true)
    expect(typesMatch('number', 'Review')).toBe(false)
    expect(typesMatch('list<string>', 'string')).toBe(false)
  })
})

describe('pinColorVar', () => {
  it('colours primitives, follows a list to its element, and is stable for a struct', () => {
    expect(pinColorVar('string')).toBe('--cyan')
    expect(pinColorVar('number')).toBe('--amber')
    expect(pinColorVar('bool')).toBe('--red')
    expect(pinColorVar('list<number>')).toBe('--amber')
    expect(pinColorVar('Review')).toBe(pinColorVar('Review'))
    expect(pinColorVar('Review')).toMatch(/^--/)
  })
})

describe('pinsOf / pinType', () => {
  it('derives a break and a make from their struct, and reads declared pins elsewhere', () => {
    const b = node(1, 'break', { struct: 'Review' })
    expect(pinsOf(b, types).inputs).toEqual([{ name: 'value', ty: 'Review' }])
    expect(pinsOf(b, types).outputs.map((p) => p.name)).toEqual(['score', 'ok'])
    const m = node(2, 'make', { struct: 'Review' })
    expect(pinsOf(m, types).outputs).toEqual([{ name: 'value', ty: 'Review' }])
    const c = node(3, 'cli', { command: 'x', pins: { out: [{ name: 'result', ty: 'Review' }] } })
    expect(pinType(c, 'out', null, types)).toBe('Review')
    expect(pinType(c, 'in', null, types)).toBe('any')
    expect(pinType(c, 'out', 'nope', types)).toBeNull()
  })
})

describe('refusalReason', () => {
  const num = node(1, 'cli', { command: 'x', pins: { out: [{ name: 'result', ty: 'number' }] } })
  const rev = node(2, 'cli', { command: 'x', pins: { in: [{ name: 'input', ty: 'Review' }] } })
  const plain = node(3, 'cli', { command: 'x' })
  it('names both types on a mismatch', () => {
    const why = refusalReason(num, null, rev, null, types)
    expect(why).toContain('number')
    expect(why).toContain('Review')
  })
  it('lets any and equal types through', () => {
    expect(refusalReason(num, null, plain, null, types)).toBeNull()
    const brk = node(4, 'break', { struct: 'Review' })
    expect(refusalReason(brk, 'score', num, null, types)).toBeNull()
    expect(refusalReason(brk, 'ok', rev, null, types)).toContain('bool')
  })
})

describe('shapePlan', () => {
  it('offers Break on a struct output and Make on a struct input only', () => {
    expect(shapePlan('out', 'Review', types)?.kind).toBe('break')
    expect(shapePlan('in', 'Review', types)?.title).toBe('Make Review')
    expect(shapePlan('out', 'number', types)).toBeNull()
    expect(shapePlan('out', 'list<Review>', types)).toBeNull()
  })
})

describe('validateTypeDraft', () => {
  it('rejects duplicates, reserved names, unknown types and self-containment', () => {
    expect(validateTypeDraft(types)).toBeNull()
    expect(validateTypeDraft([review, { ...review, name: 'review' }])).toContain('twice')
    expect(validateTypeDraft([{ name: 'string', fields: [] }])).toContain('valid type name')
    expect(validateTypeDraft([{ name: 'A', fields: [{ name: 'x', ty: 'Nope' }] }])).toContain('unknown')
    expect(validateTypeDraft([{ name: 'A', fields: [{ name: 'x', ty: 'list<A>' }] }])).toContain('itself')
  })
})

describe('typeUsages / pinsConfig', () => {
  it('lists what blocks deleting a type', () => {
    const c = node(3, 'cli', { command: 'x', pins: { out: [{ name: 'result', ty: 'Review' }] } }, 'Src')
    expect(typeUsages('Review', [c, node(4, 'break', { struct: 'Review' }, 'Brk')], types)).toEqual([
      'Src · result',
      'Brk',
    ])
    expect(typeUsages('Review', [], types)).toEqual([])
  })
  it('drops empty sides and trims names', () => {
    expect(pinsConfig({ inputs: [], outputs: [] })).toBeUndefined()
    expect(pinsConfig({ inputs: [], outputs: [{ name: ' r ', ty: 'string' }] })).toEqual({
      out: [{ name: 'r', ty: 'string' }],
    })
  })
})

describe('handles and default pins', () => {
  it('round-trips a typed handle id and names the default pin', async () => {
    const { effectivePin, pinHandleId, pinOfHandle } = await import('./workflowTypes')
    expect(pinOfHandle('out', pinHandleId('out', 'score'))).toBe('score')
    expect(pinOfHandle('in', pinHandleId('out', 'score'))).toBeNull()
    expect(pinOfHandle('out', 'true')).toBeNull()
    const c = node(3, 'cli', { command: 'x', pins: { out: [{ name: 'result', ty: 'Review' }] } })
    expect(effectivePin(c, 'out', null, types)).toBe('result')
    expect(effectivePin(c, 'in', null, types)).toBeNull()
    expect(effectivePin(node(4, 'break', { struct: 'Review' }), 'in', null, types)).toBe('value')
  })
})

describe('server pins, wire kind and data inputs (naru task 2537)', () => {
  const serverCli = (id: number, title: string): WorkflowNode => ({
    ...node(id, 'cli', { command: 'x' }, title),
    pins: {
      in: [{ name: 'stdin', ty: 'string' }],
      out: [
        { name: 'stdout', ty: 'string' },
        { name: 'stderr', ty: 'string' },
        { name: 'exit_code', ty: 'number' },
      ],
    },
  })
  const edge = (id: number, from: number, to: number, kind: 'exec' | 'data', from_pin: string | null, to_pin: string | null) => ({
    id, workflow_id: 1, from_node: from, to_node: to, branch: null, from_pin, to_pin, kind,
  })

  it('shows the server pins after the declared ones, but defaults stay declared-only', async () => {
    const { pinsOf, pinType, effectivePin } = await import('./workflowTypes')
    const a = serverCli(1, 'A')
    expect(pinsOf(a, types).outputs.map((p) => p.name)).toEqual(['stdout', 'stderr', 'exit_code'])
    expect(pinType(a, 'out', 'exit_code', types)).toBe('number')
    expect(pinType(a, 'out', null, types)).toBe('any')
    expect(effectivePin(a, 'out', null, types)).toBeNull()
    // A declared pin of the same name wins, type included, and is listed once.
    const d = { ...a, config: { command: 'x', pins: { out: [{ name: 'stderr', ty: 'Review' }] } } }
    expect(pinsOf(d, types).outputs).toEqual([
      { name: 'stderr', ty: 'Review' },
      { name: 'stdout', ty: 'string' },
      { name: 'exit_code', ty: 'number' },
    ])
  })

  it('makes pin-to-pin a data wire, flow handles and break/make exec', async () => {
    const { wireKind } = await import('./workflowTypes')
    const a = serverCli(1, 'A')
    const b = serverCli(2, 'B')
    expect(wireKind(a, 'stderr', b, 'stdin')).toBe('data')
    expect(wireKind(a, 'stderr', b, null)).toBe('exec')
    expect(wireKind(a, null, b, 'stdin')).toBe('exec')
    expect(wireKind(a, 'stdout', node(3, 'break', { struct: 'Review' }), 'value')).toBe('exec')
    expect(wireKind(node(4, 'make', { struct: 'Review' }), 'value', b, 'stdin')).toBe('exec')
  })

  it('attaches exec edges to exec arrows and data edges to pins (task 2539)', async () => {
    const { edgeHandles, FLOW_IN, FLOW_OUT } = await import('./workflowTypes')
    const a = serverCli(1, 'A')
    const b = serverCli(2, 'B')
    // A declared output pin is the default pin, yet an exec edge never takes it.
    const t = { ...node(3, 'trigger', { pins: { out: [{ name: 'event', ty: 'string' }] } }), pins: { in: [], out: [{ name: 'event', ty: 'string' }] } }
    const flow = { sourceHandle: FLOW_OUT, targetHandle: FLOW_IN }
    expect(edgeHandles(edge(1, 1, 2, 'exec', null, null), a, b, types)).toEqual(flow)
    expect(edgeHandles(edge(1, 3, 1, 'exec', null, null), t, a, types)).toEqual(flow)
    // Pins named on an exec edge between ordinary nodes are ignored.
    expect(edgeHandles(edge(1, 1, 2, 'exec', 'stderr', 'stdin'), a, b, types)).toEqual(flow)
    // A labelled exit (branch verdict, failure) is its own handle.
    expect(edgeHandles({ ...edge(1, 1, 2, 'exec', null, null), branch: 'failure' }, a, b, types)).toEqual({
      sourceHandle: 'failure',
      targetHandle: FLOW_IN,
    })
    // A failure exit may feed its error text into a named pin (task 2536).
    expect(edgeHandles({ ...edge(1, 1, 2, 'exec', null, 'stdin'), branch: 'failure' }, a, b, types)).toEqual({
      sourceHandle: 'failure',
      targetHandle: 'in:stdin',
    })
    // A labelled-exit card has no exec-out arrow: no branch keeps the old fallback.
    expect(edgeHandles(edge(1, 5, 2, 'exec', null, null), node(5, 'branch', {}), b, types).sourceHandle).toBeNull()
    // A data edge joins its pins.
    expect(edgeHandles(edge(1, 1, 2, 'data', 'stderr', 'stdin'), a, b, types)).toEqual({
      sourceHandle: 'out:stderr',
      targetHandle: 'in:stdin',
    })
    // A break/make has only pins, and the wire into it keeps its named pin.
    const br = node(4, 'break', { struct: 'Review' })
    expect(edgeHandles(edge(1, 1, 4, 'exec', 'stdout', 'value'), a, br, types)).toEqual({
      sourceHandle: 'out:stdout',
      targetHandle: 'in:value',
    })
    expect(edgeHandles(edge(1, 1, 4, 'exec', null, null), a, br, types)).toEqual({
      sourceHandle: FLOW_OUT,
      targetHandle: 'in:value',
    })
    expect(edgeHandles(edge(1, 4, 2, 'exec', 'score', null), br, b, types)).toEqual({
      sourceHandle: 'out:score',
      targetHandle: FLOW_IN,
    })
  })

  it('refuses a drag joining a data pin to an exec arrow', async () => {
    const { mixedWireReason } = await import('./workflowTypes')
    const a = serverCli(1, 'A')
    const b = serverCli(2, 'B')
    expect(mixedWireReason(a, 'stderr', b, null)).toMatch(/data pin to an exec arrow/)
    expect(mixedWireReason(a, null, b, 'stdin')).toMatch(/exec arrow to a data pin/)
    expect(mixedWireReason(a, null, b, null)).toBeNull()
    expect(mixedWireReason(a, 'stderr', b, 'stdin')).toBeNull()
    expect(mixedWireReason(a, 'stdout', node(4, 'break', { struct: 'Review' }), 'value')).toBeNull()
    expect(mixedWireReason(node(4, 'make', { struct: 'Review' }), 'value', b, null)).toBeNull()
  })

  it('lists the data wires into a node and what each one fills', async () => {
    const { dataInputs } = await import('./workflowTypes')
    const a = serverCli(1, 'A')
    const b = serverCli(2, 'B')
    const p = node(3, 'prompt', { prompt: 'x' }, 'P')
    const nodes = [a, b, p]
    const edges = [
      edge(10, 1, 2, 'exec', null, null),
      edge(12, 1, 2, 'data', 'stdout', 'stdin'),
      edge(11, 1, 2, 'data', 'stderr', 'stdin'),
      edge(13, 1, 3, 'data', 'stdout', 'model'),
      edge(14, 2, 3, 'data', 'stdout', 'input'),
    ]
    expect(dataInputs(b, edges, nodes)).toEqual([
      { pin: 'stdin', from: 'A', fromPin: 'stderr', feedsInput: true, shadowed: false },
      { pin: 'stdin', from: 'A', fromPin: 'stdout', feedsInput: true, shadowed: true },
    ])
    expect(dataInputs(p, edges, nodes).map((d) => [d.pin, d.feedsInput, d.shadowed])).toEqual([
      ['model', false, false],
      ['input', true, false],
    ])
    expect(dataInputs(a, edges, nodes)).toEqual([])
  })
})

describe('execOutputTaken (naru task 2868)', () => {
  const edge = (from_node: number, kind: 'exec' | 'data', branch: string | null, from_pin: string | null = null) => ({
    from_node,
    kind,
    branch,
    from_pin,
  })
  const cli = node(1, 'cli', {})
  const par = node(2, 'parallel', { outputs: ['1', '2'] })
  const brk = node(3, 'break', { struct: 'Review' })

  it('a plain exit with an exec edge is taken', () => {
    expect(execOutputTaken([edge(1, 'exec', null)], cli, null, null)).toBe(true)
    expect(execOutputTaken([], cli, null, null)).toBe(false)
  })
  it('a labelled exit is taken per label', () => {
    const edges = [edge(2, 'exec', '1')]
    expect(execOutputTaken(edges, par, '1', null)).toBe(true)
    expect(execOutputTaken(edges, par, '2', null)).toBe(false)
  })
  it('the failure exit is its own output', () => {
    expect(execOutputTaken([edge(1, 'exec', 'failure')], cli, null, null)).toBe(false)
    expect(execOutputTaken([edge(1, 'exec', 'failure')], cli, 'failure', null)).toBe(true)
    expect(execOutputTaken([edge(1, 'exec', null)], cli, 'failure', null)).toBe(false)
  })
  it('a break node is keyed by its pin', () => {
    const edges = [edge(3, 'exec', null, 'score')]
    expect(execOutputTaken(edges, brk, null, 'score')).toBe(true)
    expect(execOutputTaken(edges, brk, null, 'ok')).toBe(false)
  })
  it('a make node is keyed by branch, not pin', () => {
    const make = node(4, 'make', { struct: 'Review' })
    expect(execOutputTaken([edge(4, 'exec', null, 'score')], make, null, 'ok')).toBe(true)
  })
  it('data edges never count, and other nodes edges are ignored', () => {
    expect(execOutputTaken([edge(1, 'data', null, 'out')], cli, null, null)).toBe(false)
    expect(execOutputTaken([edge(9, 'exec', null)], cli, null, null)).toBe(false)
  })
})

describe('parallel exits (naru task 2868)', () => {
  it('an edge leaves on its label handle', () => {
    const par = node(2, 'parallel', { outputs: ['1', '2'] })
    const to = node(5, 'cli', {})
    const h = edgeHandles({ kind: 'exec', branch: '2', from_pin: null, to_pin: null }, par, to, [])
    expect(h.sourceHandle).toBe('2')
  })
})

describe('join inputs (naru task 2882)', () => {
  const join = node(9, 'join', { inputs: ['a', 'b', 'c'] })
  const cli = node(1, 'cli', {})
  const exec = (to_pin: string | null, branch: string | null = null) => ({ kind: 'exec' as const, branch, from_pin: null, to_pin })

  it('an exec edge into a join attaches to its to_pin input handle', () => {
    expect(edgeHandles(exec('b'), cli, join, []).targetHandle).toBe(joinInHandleId('b'))
  })
  it('a legacy null or unknown to_pin attaches to the first input', () => {
    expect(edgeHandles(exec(null), cli, join, []).targetHandle).toBe(joinInHandleId('a'))
    expect(edgeHandles(exec('zz'), cli, join, []).targetHandle).toBe(joinInHandleId('a'))
  })
  it('a failure edge into a join lands on an input too, not a data pin', () => {
    expect(edgeHandles(exec('c', 'failure'), cli, join, []).targetHandle).toBe(joinInHandleId('c'))
  })
  it('any other target keeps its single exec-in arrow', () => {
    expect(edgeHandles(exec(null), join, cli, []).targetHandle).toBe('flow-in')
  })
  it('round-trips a handle id to its label', () => {
    expect(joinInputOfHandle(joinInHandleId('x:y'))).toBe('x:y')
    expect(joinInputOfHandle('flow-in')).toBeNull()
    expect(joinInputOfHandle(null)).toBeNull()
  })
  it('refuses a second exec edge into the same input, only', () => {
    const edges = [{ to_node: 9, kind: 'exec' as const, to_pin: 'a' }]
    expect(joinInputTaken(edges, join, 'a')).toBe(true)
    expect(joinInputTaken(edges, join, 'b')).toBe(false)
    expect(INPUT_TAKEN_MESSAGE).toBe('This input already has a connection. Add an input to the Join.')
  })
  it('a legacy null to_pin edge takes the first input', () => {
    const edges = [{ to_node: 9, kind: 'exec' as const, to_pin: null }]
    expect(joinInputTaken(edges, join, 'a')).toBe(true)
    expect(joinInputTaken(edges, join, 'b')).toBe(false)
  })
  it('ignores data edges, other targets and non-join targets', () => {
    expect(joinInputTaken([{ to_node: 9, kind: 'data' as const, to_pin: 'a' }], join, 'a')).toBe(false)
    expect(joinInputTaken([{ to_node: 8, kind: 'exec' as const, to_pin: 'a' }], join, 'a')).toBe(false)
    expect(joinInputTaken([{ to_node: 1, kind: 'exec' as const, to_pin: null }], cli, null)).toBe(false)
  })
  it('a wire onto a join input is exec; a data pin onto it is refused', () => {
    expect(wireKind(cli, null, join, null)).toBe('exec')
    expect(mixedWireReason(cli, null, join, null)).toBeNull()
    expect(mixedWireReason(cli, 'out', join, null)).toMatch(/data pin to an exec arrow/)
  })
})

describe('execCarries (naru task 3034)', () => {
  let nextId = 100
  const wire = (
    from: number,
    to: number,
    kind: 'exec' | 'data' = 'exec',
    o: { branch?: string | null; from_pin?: string | null; to_pin?: string | null } = {},
  ) => ({
    id: nextId++, workflow_id: 1, from_node: from, to_node: to, kind,
    branch: o.branch ?? null, from_pin: o.from_pin ?? null, to_pin: o.to_pin ?? null,
  })
  const cat = node(9, 'cli', { command: 'cat' })
  const carries = (from: WorkflowNode, to: WorkflowNode = cat, o = {}, extra: ReturnType<typeof wire>[] = []) => {
    const e = wire(from.id, to.id, 'exec', o)
    return execCarries(e, from, to, [e, ...extra], [from, to])
  }

  it('names what each source kind passes on, as run_node does', () => {
    const cases: [WorkflowNode['kind'], Record<string, unknown>, string][] = [
      ['trigger', {}, 'input'],
      ['schedule', {}, 'input'],
      ['webhook', {}, 'body'],
      ['cli', {}, 'stdout'],
      ['script', {}, 'stdout'],
      ['prompt', {}, 'reply'],
      ['agent', {}, 'reply'],
      ['delay', {}, 'input'],
      ['notify', {}, 'input'],
      ['parallel', {}, 'input'],
      ['join', {}, 'input'],
      ['decide', {}, 'choice'],
      ['switch', {}, 'choice'],
      ['output', {}, 'receipt'],
      ['foreach', {}, 'results'],
      ['mapfilter', {}, 'list'],
      ['parse-json', {}, 'json'],
      ['http', {}, 'response'],
      ['git', {}, 'result'],
      ['verify', {}, 'nothing'],
      ['retry', { wrap: { kind: 'cli', config: {} } }, 'stdout'],
      ['retry', { wrap: { kind: 'git', config: {} } }, 'json'],
    ]
    for (const [kind, config, want] of cases) expect([kind, carries(node(1, kind, config))]).toEqual([kind, want])
  })

  it('follows branches, failure exits and named source pins', () => {
    expect(carries(node(1, 'branch', {}), cat, { branch: 'true' })).toBe('input')
    expect(carries(node(1, 'cli', {}), cat, { branch: 'failure' })).toBe('error')
    expect(carries(node(1, 'trycatch', { wrap: { kind: 'prompt' } }), cat, { branch: 'ok' })).toBe('reply')
    expect(carries(node(1, 'trycatch', { wrap: { kind: 'prompt' } }), cat, { branch: 'caught' })).toBe('error')
    expect(carries(node(1, 'cli', {}), cat, { from_pin: 'stderr' })).toBe('stderr')
    expect(carries(node(1, 'git', {}), cat, { from_pin: 'status' })).toBe('status')
    expect(carries(node(1, 'agent', {}), cat, { from_pin: 'status' })).toBe('status')
    expect(carries(node(1, 'break', { struct: 'Review' }), cat, { from_pin: 'score' })).toBe('score')
  })

  it('shows nothing once a data wire feeds the target input', () => {
    const src = node(1, 'cli', {})
    const other = node(2, 'cli', {})
    expect(carries(src, cat, {}, [wire(other.id, cat.id, 'data', { from_pin: 'stdout', to_pin: 'stdin' })])).toBeNull()
    // A prompt's model pin replaces the model, not the input.
    const p = node(3, 'prompt', {})
    expect(carries(src, p, {}, [wire(other.id, p.id, 'data', { from_pin: 'stdout', to_pin: 'model' })])).toBe('stdout')
    expect(carries(src, p, {}, [wire(other.id, p.id, 'data', { from_pin: 'stdout', to_pin: 'input' })])).toBeNull()
    // Into a make, a data wire takes over only the field it fills.
    const mk = node(4, 'make', { struct: 'Review' })
    const field = [wire(other.id, mk.id, 'data', { from_pin: 'stdout', to_pin: 'score' })]
    expect(carries(src, mk, { to_pin: 'score' }, field)).toBeNull()
    expect(carries(src, mk, { to_pin: 'ok' }, field)).toBe('stdout')
    expect(carries(src, mk)).toBeNull()
    expect(carries(node(1, 'output', { target: 'reply' }))).toBe('reply')
  })

  it('shows nothing into an always node, and nothing on a data wire', () => {
    expect(carries(node(1, 'cli', {}), node(5, 'cli', { always: true }))).toBeNull()
    const d = wire(1, cat.id, 'data', { from_pin: 'stdout', to_pin: 'stdin' })
    expect(execCarries(d, node(1, 'cli', {}), cat, [d], [cat])).toBeNull()
  })
})
