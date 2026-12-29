// Runs the asset step on crafted models. scripts/check-assets.sh runs it, and so does the site build.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { Document, Logger, NodeIO } from '@gltf-transform/core';
import { parse } from 'jsonc-parser';
import { GLTF_TURN, partNodes } from './geometry.mjs';
import { LIMITS, OVER, tooLarge } from './limits.mjs';

const STEP = join(dirname(fileURLToPath(import.meta.url)), 'asset-step.mjs');
const quiet = new Logger(Logger.Verbosity.ERROR);
const io = new NodeIO().setLogger(quiet);
const { FORCE_COLOR, NO_COLOR, ...env } = process.env;

/** A GLB whose root carries `turn`, glTF's own unless given, with `nodes` as
 * `{name, points (mm), children}` under it. */
async function glb(nodes, turn = GLTF_TURN, mode = 0) {
  const doc = new Document().setLogger(quiet);
  const buffer = doc.createBuffer();
  const root = doc.createNode('root').setRotation(turn);
  doc.createScene().addChild(root);
  const material = doc.createMaterial('plastic');
  const add = (parent, spec) => {
    const node = doc.createNode(spec.name ?? '');
    if (spec.points) {
      const positions = doc
        .createAccessor()
        .setType('VEC3')
        .setArray(new Float32Array(spec.points.flat().map((v) => v / 1000)))
        .setBuffer(buffer);
      node.setMesh(doc.createMesh().addPrimitive(doc.createPrimitive().setMode(mode).setAttribute('POSITION', positions).setMaterial(material)));
    }
    parent.addChild(node);
    (spec.children ?? []).forEach((child) => add(node, child));
  };
  nodes.forEach((spec) => add(root, spec));
  return Buffer.from(await io.writeBinary(doc));
}

const FACE = [
  [-0.5, -0.5, -1],
  [0.5, -0.5, -1],
  [0.5, 0.5, -1],
  [-0.5, 0.5, -1],
];

const leg = (over = {}) => ({ lead: 1, node: 'lead', also: [], at: [0, 0, -1], axis: [0, 0, -1], kind: 'leg', ...over });

/** A one-lead part whose lead ends in a face centred on (0, 0, -1), above a body at z = 1. */
function leaded(id, { nodes = [], anchor = {}, part = {} } = {}) {
  return {
    part: { format: 1, part: id, pins: { a: [1] }, ...part },
    nodes: [{ name: 'lead', points: FACE }, { name: 'body', points: [[0, 0, 1]] }, ...nodes],
    anchors: { part: id, units: 'mm', anchors: [leg(anchor)] },
  };
}

function board(id, children, layout, nodes = [{ name: 'pcb', points: [[0, 0, 1]] }]) {
  const parts = Object.fromEntries(Object.entries(children).map(([role, type]) => [role, { type }]));
  return { part: { format: 1, part: id, parts, layout }, nodes };
}

const BLOCK = { part: { format: 1, part: 'block' }, nodes: [{ name: 'body', points: [[0, 0, 0], [0, 0, 2]] }] };

const writePart = (fx, id, part) => writeFileSync(join(fx.parts, id, 'part.jsonc'), JSON.stringify(part));

async function fixture(t, specs) {
  const root = mkdtempSync(join(tmpdir(), 'asset-step-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const fx = { raw: join(root, 'raw'), parts: join(root, 'parts') };
  for (const [id, spec] of Object.entries(specs)) {
    mkdirSync(join(fx.parts, id), { recursive: true });
    writePart(fx, id, spec.part);
    writeFileSync(join(fx.parts, id, 'model.py'), spec.script ?? `print(${JSON.stringify(id)})\n`);
    if (!spec.nodes) continue;
    const raw = join(fx.raw, id);
    mkdirSync(raw, { recursive: true });
    writeFileSync(join(raw, `${id}.glb`), await glb(spec.nodes, spec.turn, spec.mode));
    if (spec.anchors) {
      const text = typeof spec.anchors === 'string' ? spec.anchors : JSON.stringify(spec.anchors);
      writeFileSync(join(raw, `${id}.anchors.json`), text);
    }
  }
  return fx;
}

function run(fx, ids) {
  const args = [STEP, '--raw', fx.raw, '--parts', fx.parts, ...ids];
  const { status, stdout, stderr } = spawnSync(process.execPath, args, { encoding: 'utf8', env });
  const lines = stdout.trimEnd().split('\n');
  return { status, stdout, stderr, line: (id) => lines.find((l) => l.split(/\s+/)[1] === id) };
}

const files = (fx, id) => readdirSync(join(fx.parts, id)).sort();
const asset = (fx, id) => JSON.parse(readFileSync(join(fx.parts, id, 'asset.json'), 'utf8'));

test('the root turn may carry either sign, and no other turn', async (t) => {
  const s = Math.SQRT1_2;
  const fx = await fixture(t, {
    negated: { ...leaded('negated'), turn: [s, 0, 0, -s] },
    upside: { ...leaded('upside'), turn: [s, 0, 0, s] },
  });
  const out = run(fx, ['negated', 'upside']);
  assert.match(out.line('negated'), /^ok/);
  assert.match(out.line('upside'), /^FAIL {2}upside {2}frame: the root must carry only glTF's -90 degree turn about X/);
});

test('a two-number `at` places a child at z = 0', async (t) => {
  const fx = await fixture(t, {
    block: BLOCK,
    flipped: board('flipped', { u1: 'block' }, { u1: { at: [0, 0], rotate: [180, 0, 0] } }),
    raised: board('raised', { u1: 'block' }, { u1: { at: [0, 0, 5], rotate: [180, 0, 0] } }),
  });
  const out = run(fx, ['block', 'flipped', 'raised']);
  assert.equal(out.status, 1);
  assert.match(out.line('flipped'), /^FAIL {2}flipped {2}composition: placed by the layout, node `u1\/\(unnamed\)` reaches z = -2\.000 mm/);
  assert.match(out.line('raised'), /^ok/);
  assert.deepEqual(asset(fx, 'raised').checks.composition, { children: 1, lowest_node: 'pcb', z_mm: 1, draw_calls: 2 });
});

test('a vertex that is not a finite number fails seating and composition', async (t) => {
  const fx = await fixture(t, {
    block: BLOCK,
    'nan-body': leaded('nan-body', { nodes: [{ name: 'shell', points: [[0, 0, NaN]] }] }),
    'nan-also': leaded('nan-also', { nodes: [{ name: 'tab', points: [[0, 0, NaN]] }], anchor: { also: ['tab'] } }),
    'short-rotate': board('short-rotate', { u1: 'block' }, { u1: { at: [0, 0, 5], rotate: [180] } }),
  });
  const out = run(fx, ['block', 'nan-body', 'nan-also', 'short-rotate']);
  assert.match(out.line('nan-body'), /seating: node `shell` has a vertex that is not a finite number/);
  assert.match(out.line('nan-also'), /seating: node `tab` has a vertex that is not a finite number/);
  assert.match(out.line('short-rotate'), /composition: placed by the layout, node `u1\/\(unnamed\)` has a vertex that is not a finite number/);
});

test('a lead is the mesh of the node its anchor names', async (t) => {
  const fx = await fixture(t, {
    grouped: {
      part: { format: 1, part: 'grouped', pins: { a: [1] } },
      nodes: [{ name: 'lead', children: [{ name: 'lead-mesh', points: FACE }] }],
      anchors: { part: 'grouped', units: 'mm', anchors: [leg({ at: [99, 99, 99] })] },
    },
    decorated: {
      part: { format: 1, part: 'decorated', pins: { a: [1] } },
      nodes: [{ name: 'lead', points: FACE, children: [{ name: 'decoration', points: [[0, 0, -5]] }] }],
      anchors: { part: 'decorated', units: 'mm', anchors: [leg()] },
    },
  });
  const out = run(fx, ['decorated', 'grouped']);
  assert.match(out.line('grouped'), /anchors: lead 1's node `lead` has no vertices of its own/);
  assert.match(out.line('decorated'), /seating: node `decoration` reaches z = -5\.000 mm/);
});

test('a socket cut into the body has no node, keeps none, and needs a vertex within 1 mm', async (t) => {
  const socket = (over) => ({ lead: 1, node: null, also: [], at: [0, 0, 2], axis: [0, 0, 1], kind: 'socket', ...over });
  const cut = (id, over, nodes = [{ name: 'body', points: [[0, 0, 0], [0.5, 0.5, 2]] }]) => ({
    part: { format: 1, part: id, pins: { a: [1] } },
    nodes,
    anchors: { part: id, units: 'mm', anchors: [socket(over)] },
  });
  const fx = await fixture(t, {
    holed: cut('holed', {}),
    missed: cut('missed', { at: [5, 5, 2] }),
    nodeless: cut('nodeless', { kind: 'leg', axis: [0, 0, -1], at: [0, 0, 0] }),
  });
  const out = run(fx, ['holed', 'missed', 'nodeless']);
  assert.match(out.line('holed'), /^ok {4}holed {2}kept 0 nodes, 1 draw calls/);
  assert.deepEqual(asset(fx, 'holed').kept_nodes, []);
  assert.match(out.line('missed'), /anchors: lead 1 is a socket cut into the body at \(5, 5, 2\), and no vertex of the model is within 1 mm of it/);
  assert.match(out.line('nodeless'), /anchors: anchor 1's `node` must be a node name, or null on a socket cut into the body, and is null/);
});

test('leads that share a node each need a tip of their own near the anchor', async (t) => {
  const row = (id, second) => ({
    part: { format: 1, part: id, pins: { a: [1], b: [2] } },
    nodes: [{ name: 'pins', points: [...FACE, ...FACE.map(([x, y, z]) => [x + 2.54, y, z])] }, { name: 'body', points: [[0, 0, 1]] }],
    anchors: { part: id, units: 'mm', anchors: [leg({ node: 'pins' }), leg({ lead: 2, node: 'pins', at: second })] },
  });
  const fx = await fixture(t, { row: row('row', [2.54, 0, -1]), short: row('short', [2.54, 0, -2]), away: row('away', [6, 0, -1]) });
  const out = run(fx, ['away', 'row', 'short']);
  assert.match(out.line('row'), /^ok/);
  assert.match(out.line('short'), /anchors: lead 2's node `pins` ends at/);
  assert.match(out.line('away'), /anchors: lead 2's node `pins` has no vertex within 1 mm of its axis/);
});

test('the tip is the centroid of the vertices within 0.001 mm of the furthest', async (t) => {
  const spiked = leaded('spiked');
  spiked.nodes[0].points = [...FACE.slice(0, 3), [-0.5, 0.5, -1.0002]];
  const stepped = leaded('stepped');
  stepped.nodes[0].points = [...FACE, [0.5, 0.5, -0.998]];
  const fx = await fixture(t, { spiked, stepped });
  const out = run(fx, ['spiked', 'stepped']);
  assert.equal(out.status, 0, `${out.line('spiked')}\n${out.line('stepped')}`);
  assert.ok(asset(fx, 'spiked').checks.anchors.largest_miss_mm < 0.001);
  assert.equal(asset(fx, 'stepped').checks.anchors.largest_miss_mm, 0);
});

test("a model.py child's pad that sinks below its parent fails composition by name", async (t) => {
  const sunk = {
    part: { format: 1, part: 'sunk', pins: { a: [1] } },
    nodes: [
      { name: 'lead-1', points: [[-0.5, 0, -0.4], [0.5, 0, -0.4]] },
      { name: 'body', points: [[0, 0, 1]] },
    ],
    anchors: {
      part: 'sunk',
      units: 'mm',
      anchors: [leg({ node: 'lead-1', at: [0, 0, -0.4], kind: 'pad' })],
    },
  };
  const fx = await fixture(t, {
    sunk,
    holder: board('holder', { c1: 'sunk' }, { c1: { at: [0, 0, 0] } }),
  });
  const out = run(fx, ['sunk', 'holder']);
  assert.match(out.line('sunk'), /^ok/);
  assert.equal(existsSync(join(fx.parts, 'sunk', 'sunk.source.glb')), false);
  assert.deepEqual(asset(fx, 'sunk').kept_nodes, []);
  assert.match(out.line('holder'), /composition: placed by the layout, node `c1\/\(unnamed\)` reaches z = -0\.400 mm/);
});

test("composition places a child's own children", async (t) => {
  const fx = await fixture(t, {
    block: BLOCK,
    mid: board('mid', { b: 'block' }, { b: { at: [10, 0, 0] } }),
    flat: board('flat', { m: 'mid' }, { m: { at: [0, 0, 0] } }),
    tilted: board('tilted', { m: 'mid' }, { m: { at: [0, 0, 0], rotate: [0, 20, 0] } }),
  });
  const out = run(fx, ['tilted', 'flat', 'mid', 'block']);
  assert.match(out.line('tilted'), /composition: placed by the layout, node `m\/b\/\(unnamed\)` reaches z = -3\.420 mm/);
  assert.match(out.line('flat'), /^ok {4}flat {2}kept 0 nodes, 1, composed 3 draw calls/);
});

test("a joint on a child's node needs a node the child's GLB keeps", async (t) => {
  const slide = { slide: [0, 0, -1], range: { value: 1, unit: 'mm' } };
  const knob = { part: { format: 1, part: 'knob', joints: { press: { node: 'cap', ...slide } } }, nodes: [{ name: 'cap', points: [[0, 0, 1]] }] };
  const holder = (id, node) => {
    const spec = board(id, { k: 'knob' }, { k: { at: [0, 0, 0] } });
    return { ...spec, part: { ...spec.part, joints: { tilt: { node, turn: [0, 1, 0], range: { value: 46, unit: 'deg' } } } } };
  };
  const fx = await fixture(t, { knob, good: holder('good', 'k/cap'), lid: holder('lid', 'k/lid'), lost: holder('lost', 'z/cap'), deep: holder('deep', 'k/cap/top') });
  const out = run(fx, ['knob', 'good', 'lid', 'lost', 'deep']);
  assert.match(out.line('good'), /^ok/);
  assert.deepEqual(asset(fx, 'good').kept_nodes, []);
  assert.match(out.line('lid'), /^FAIL {2}lid {2}names: joint node `k\/lid` is in knob's GLB 0 times, not once$/);
  assert.match(out.line('lost'), /^FAIL {2}lost {2}names: joint node `z\/cap` names no child `z` of this part$/);
  assert.match(out.line('deep'), /^FAIL {2}deep {2}names: joint node `k\/cap\/top` must be `<child>\/<node>`$/);
});

test('a part that holds itself fails composition', async (t) => {
  const fx = await fixture(t, { loop: { ...BLOCK, part: { format: 1, part: 'loop' } } });
  assert.equal(run(fx, ['loop']).status, 0);
  writePart(fx, 'loop', { format: 1, part: 'loop', parts: { self: { type: 'loop' } }, layout: { self: { at: [0, 0, 0] } } });
  const out = run(fx, ['loop']);
  assert.match(out.line('loop'), /^FAIL {2}loop {2}composition: child `self` closes a cycle: loop holds loop$/);
  assert.equal(out.stderr, '');
});

test('two children of one type, and a diamond, are not a cycle', async (t) => {
  const fx = await fixture(t, {
    block: BLOCK,
    twins: board('twins', { u1: 'block', u2: 'block', u3: 'block' }, { u1: { at: [0, 0, 0] }, u2: { at: [5, 0, 0] }, u3: { at: [10, 0, 0] } }),
    mid: board('mid', { b: 'block' }, { b: { at: [0, 0, 0] } }),
    diamond: board('diamond', { m1: 'mid', m2: 'mid' }, { m1: { at: [0, 0, 0] }, m2: { at: [10, 0, 0] } }),
  });
  const out = run(fx, ['block', 'twins', 'mid', 'diamond']);
  assert.equal(out.status, 0, out.stdout);
  assert.match(out.line('twins'), /^ok/);
  assert.match(out.line('diamond'), /^ok/);
});

test('a model over a limit fails, alone and with the parts on it', async (t) => {
  const sheet = (id, triangles) => ({
    part: { format: 1, part: id },
    nodes: [{ name: 'body', points: Array.from({ length: triangles * 3 }, (_, i) => [i % 7, i % 5, 1]) }],
    mode: 4,
  });
  const at = (n) => Object.fromEntries(Array.from({ length: n }, (_, i) => [`u${i}`, { at: [0, 0, 0] }]));
  const many = (id, n) => board(id, Object.fromEntries(Object.keys(at(n)).map((role) => [role, 'large'])), at(n));
  const fx = await fixture(t, { large: sheet('large', LIMITS.with_parts / 5), larger: sheet('larger', LIMITS.triangles + 1), five: many('five', 5), six: many('six', 6) });
  const out = run(fx, ['large', 'larger', 'five', 'six']);
  assert.match(out.line('large'), /^ok/);
  assert.match(out.line('larger'), /^FAIL {2}larger {2}size: the model has 8001 triangles, and may have 8000$/);
  assert.match(out.line('five'), /^ok/);
  assert.match(out.line('six'), /^FAIL {2}six {2}size: the model has 30000 triangles with the parts on it, and may have 25000$/);
  assert.match(tooLarge('any', { bytes: LIMITS.bytes + 1 }), /250001 bytes/);
});

test('every catalog part is within the limits, and one over them is listed at its size', async () => {
  const parts = join(dirname(STEP), '../../parts');
  const own = new Map();
  for (const id of readdirSync(parts)) {
    const path = join(parts, id, `${id}.glb`);
    const bytes = readFileSync(path);
    const triangles = partNodes((await io.readBinary(bytes)).setLogger(quiet)).reduce((sum, n) => sum + n.triangles, 0);
    const children = Object.values(parse(readFileSync(join(parts, id, 'part.jsonc'), 'utf8')).parts ?? {});
    own.set(id, { triangles, bytes: bytes.length, children: children.map((child) => child.type) });
  }
  const whole = (id) => own.get(id).children.reduce((sum, child) => sum + whole(child), own.get(id).triangles);
  for (const [id, { triangles, bytes, children }] of own) {
    const sizes = { triangles, bytes, ...(children.length ? { with_parts: whole(id) } : {}) };
    assert.equal(tooLarge(id, sizes), null, id);
    for (const [key, listed] of Object.entries(OVER[id] ?? {})) {
      assert.equal(sizes[key], listed, `${id} shrank, so lower its ${key} in limits.mjs, or drop it at ${LIMITS[key]} or less`);
    }
  }
});

test('a part whose body and children are all leads has no lowest node', async (t) => {
  const pins = (id) => ({
    part: { format: 1, part: id, pins: { a: [1] } },
    nodes: [{ name: 'pin', points: [[0, 0, -2]] }],
    anchors: { part: id, units: 'mm', anchors: [leg({ node: 'pin', at: [0, 0, -2] })] },
  });
  const header = pins('header');
  const doubled = pins('doubled');
  doubled.part = { ...doubled.part, parts: { j1: { type: 'header' } }, layout: { j1: { at: [5, 0, 0] } } };
  const fx = await fixture(t, { header, doubled });
  const out = run(fx, ['header', 'doubled']);
  assert.equal(out.status, 0, out.line('doubled'));
  assert.deepEqual(asset(fx, 'doubled').checks.composition, { children: 1, lowest_node: null, z_mm: null, draw_calls: 2 });
});

test('a bad input fails its part, and the run goes on to the next part', async (t) => {
  const shapes = {
    'no-also': { also: undefined },
    'short-at': { at: [0, -1] },
    'short-axis': { axis: [0, -1] },
    'bad-kind': { kind: 'pin' },
  };
  const specs = Object.fromEntries(Object.entries(shapes).map(([id, anchor]) => [id, leaded(id, { anchor })]));
  specs['not-json'] = { ...leaded('not-json'), anchors: '{"part": ' };
  specs['empty-board'] = board('empty-board', { u1: 'block' }, { u1: { at: [0, 0, 0] } }, []);
  specs.block = BLOCK;
  specs['z-last'] = leaded('z-last');
  const fx = await fixture(t, specs);
  const out = run(fx, Object.keys(specs));
  assert.equal(out.status, 1);
  assert.match(out.line('no-also'), /anchors: anchor 1's `also` must be a list of node names, and is undefined/);
  assert.match(out.line('short-at'), /anchors: anchor 1's `at` must be three finite numbers, and is \[0,-1\]/);
  assert.match(out.line('short-axis'), /anchors: anchor 1's `axis` must be three finite numbers/);
  assert.match(out.line('bad-kind'), /anchors: anchor 1's `kind` must be leg, socket or pad, and is "pin"/);
  assert.match(out.line('not-json'), /^FAIL {2}not-json {2}error: /);
  assert.match(out.line('empty-board'), /merge: the merged scene has no nodes left to draw/);
  for (const id of ['no-also', 'short-at', 'short-axis', 'bad-kind', 'not-json', 'empty-board']) {
    assert.deepEqual(files(fx, id), ['model.py', 'part.jsonc'], id);
  }
  assert.match(out.line('z-last'), /^ok/);
  assert.deepEqual(files(fx, 'z-last'), ['asset.json', 'model.py', 'part.jsonc', 'z-last.anchors.json', 'z-last.glb']);
});

test('a part that fails keeps the files of its last good run', async (t) => {
  const fx = await fixture(t, { good: leaded('good') });
  assert.equal(run(fx, ['good']).status, 0);
  const before = files(fx, 'good').map((name) => readFileSync(join(fx.parts, 'good', name)));
  const spec = leaded('good', { anchor: { at: [9, 9, 9] } });
  writeFileSync(join(fx.raw, 'good', 'good.anchors.json'), JSON.stringify(spec.anchors));
  const out = run(fx, ['good']);
  assert.match(out.line('good'), /^FAIL {2}good {2}anchors: lead 1's node `lead` ends at/);
  assert.deepEqual(
    files(fx, 'good').map((name) => readFileSync(join(fx.parts, 'good', name))),
    before,
  );
});

test('--raw reads the raw export and records model.py', async (t) => {
  const spec = leaded('good');
  const fx = await fixture(t, { good: spec });
  const folder = join(fx.parts, 'good');
  const script = 'print("model")\n';
  writeFileSync(join(folder, 'model.py'), script);
  writeFileSync(join(folder, 'good.glb'), Buffer.from('already merged'));
  const raw = join(fx.raw, 'good');
  writeFileSync(join(raw, 'good.glb'), await glb(spec.nodes));
  writeFileSync(join(raw, 'good.anchors.json'), JSON.stringify(spec.anchors));
  const args = [STEP, '--raw', fx.raw, '--parts', fx.parts, 'good'];
  const first = spawnSync(process.execPath, args, { encoding: 'utf8', env });
  assert.equal(first.status, 0, first.stdout);
  assert.match(first.stdout, /^ok\s+good /);
  const got = asset(fx, 'good');
  assert.equal(got.source.script, 'model.py');
  assert.equal(got.source.repo, undefined);
  assert.equal(got.source.inputs, undefined);
  assert.equal(got.source.sha256, createHash('sha256').update(script).digest('hex'));
  assert.equal(got.source.bytes, Buffer.byteLength(script));
  const merged = readFileSync(join(folder, 'good.glb'));
  const record = readFileSync(join(folder, 'asset.json'));
  assert.notEqual(merged.toString(), 'already merged');
  assert.equal(got.files['good.glb'].bytes, merged.length);
  assert.equal(existsSync(join(folder, 'good.source.glb')), false);
  assert.equal(got.files['good.source.glb'], undefined);
  assert.equal(got.kept_nodes.includes('lead'), true);
  const again = spawnSync(process.execPath, args, { encoding: 'utf8', env });
  assert.equal(again.status, 0, again.stdout);
  assert.deepEqual(readFileSync(join(folder, 'good.glb')), merged);
  assert.deepEqual(readFileSync(join(folder, 'asset.json')), record);
});
