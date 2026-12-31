/** Local Frameweft client. Runs directly under Node with TypeScript stripping. */
import { spawn, spawnSync, type ChildProcessByStdio } from 'node:child_process'
import type { Readable, Writable } from 'node:stream'
import { resolve } from 'node:path'
import { createInterface } from 'node:readline'

export const TASK = 'frameweft.workflow/2'
const VERSION = '2025-11-25'
type Fields = Record<string, unknown>
type Span = [number, number]
export type Scope = 'appearance' | 'object' | 'field'
export type SurfaceMode = 'result' | 'source' | 'mask' | 'erase' | 'occlusion' | 'layers' | 'shotOcclusion' | 'estimates'
type Point = [number, number]
export interface SurfaceItem {
  key: string
  x: number
  y: number
  width: number
  angle?: number
  opacity?: number
  hidden?: boolean
  content: {kind: 'image', asset: string}
    | {kind: 'video', asset: string, link?: string, fit?: 'cover' | 'contain',
       end?: 'hold' | 'loop' | 'hide', focus?: Point}
    | {kind: 'text', text: string, color: string, font?: string, bold?: boolean}
    | {kind: 'stroke', color: string, diameter: number, points: Point[]}
}
/** Replace every video with this explicit link on the current timeline. */
export interface ScreenSource {
  op: 'screenSource'
  link: string
  asset: string
}
export interface SurfaceEdit {
  op: 'surfaceArt'
  id: string
  t?: number
  artwork?: SurfaceItem[]
  aspect?: number | null
  values?: {x?: number, y?: number, scale?: number, angle?: number, text?: string, color?: string,
    font?: string, size?: number, bold?: boolean, align?: 'left' | 'center' | 'right',
    weight?: number, tracking?: number, shadow?: boolean, outline?: number, opacity?: number}
}
/** Occlusion in the source shot. The quad is normalized to the full image. */
export interface ShotOcclusion {
  id: string
  frame: number
  mode: 'shotOcclusion'
  size: Point
  sourceSize: Point
  quad: Point[]
  score: number
}
/** Inferred paint in the rectified atlas, before motion, lighting or occlusion.
 * Counts refer to the native reference size, even on a scaled preview. */
export interface SurfaceEstimates {
  id: string
  frame: number
  mode: 'estimates'
  space: 'atlas'
  size: Point
  reference: Point
  base: number
  quad: Point[]
  score: number
  fromVideo: number
  observed: SampleGroup
  donors: number[]
  spatial: SampleGroup
  directional: SampleGroup
  transmitted: SampleGroup
}
type SurfaceResult<M extends SurfaceMode> = M extends 'shotOcclusion' ? ShotOcclusion
  : M extends 'estimates' ? SurfaceEstimates : SurfaceView
export interface SurfaceView {
  id: string
  frame: number
  mode: Exclude<SurfaceMode, 'shotOcclusion' | 'estimates'>
  paintArea: [number, number, number, number] | null
  hasEstimates?: boolean
  paintRelief?: {paper: number, gain: number, limit: number, bias: [number, number, number]} | null
  digitSamples?: {
    sourceFrame: number
    samples: {digit: string, quad: Point[]}[]
    matchingCells: number[]
    missingCells: number[]
    sampledCells: number[]
  }
  size: Point
  reference: Point
  aspect: number | null
  quad: Point[]
  score: number
  mesh: boolean
  review: boolean
  primary: {text: string, original: string, kept: boolean, image: string | null,
    font: string, size: number, bold: boolean,
    align: 'left' | 'center' | 'right', tracking: number, weight: number,
    shadow: boolean, outline: number, opacity: number,
    fonts: {start: number, end: number, family: string, missing: boolean}[],
    x: number, y: number, scale: number, angle: number, color: string,
    bounds: {x: number,y: number,width: number,height: number} | null}
  bounds: Record<string, {width: number,height: number}>
  artwork: SurfaceItem[]
  screens: Record<string, {frame: number | null, frames: number, local: number, active: boolean}>
  fit: SurfaceEdit | null
  clipped: {key: string | null, edges: [number, number, number, number]}[]
}
/** Same-frame OCR suggestions. The number of votes measures agreement across resized crops. */
export interface LineReading {
  status: 'unavailable' | 'no_contrast' | 'no_text' | 'review' | 'agreement'
  language?: string
  variants: number
  candidates: {text: string, votes: number}[]
}
export interface Continuity {
  id: string
  scope?: 'surface'
  total: number
  observed?: number
  reviewFrames: number
  counts: Record<string, number>
  spans: {start: number, end: number, method: string, reason: string|null, needsReview: boolean,
    slenderForeground?: boolean, softFocus?: boolean}[]
  registration?: {samples: number, flagged: number}
  temporal: {samples: number, flagged: number, peakFrame: number|null, peakResidual: number|null, meanResidual: number|null}
  worstFrames: {t: number, kind?: 'drift'|'flash', reason: string, score: number,
    start?: number, end?: number, flashAt?: number, offset?: Point, atPose?: number, realigned?: number}[]
}
export interface PointQuery {
  frame: number
  end?: number
  space: 'source' | 'surface' | 'canvas'
  points: Point[]
}
export interface PointReport {
  id: string
  reference: Point
  aspect: number | null
  sourceSize: Point
  canvasSize: Point
  frames: {frame: number, score?: number, status: 'missing'|'missing_parent'|'tracked'|'review',
    points: {canvas: Point|null, source: Point|null, surface: Point|null,
      geometry: 'inside'|'outside_source'|'outside_surface'|'outside_canvas'|'clipped'}[]}[]
}
export interface ObjectQuery {
  id?: string
  scope?: Scope
  frame?: number
  offset?: number
}
export interface Coverage {
  visits: {range: Span, direction: -1 | 0 | 1, firstSource: number, lastSource: number}[]
  gaps: Span[]
}
export type TextSpan = {base: string, id: string, text: string} &
  ({visit: number, range?: never} | {range: Span, visit?: never})
export interface SpanReview {
  schema: 'frameweft.canvas/1'
  id: string
  revision?: string
  status: 'blocked' | 'review' | 'ready'
  range: Span
  coverage: Coverage
  untested: Span[]
  effects: Fields[]
  issues: Fields[]
  risks: Fields[]
  samples: {frame: number, pixels?: number, proof?: {id: string, pixels: number | null}}[]
}
export interface ObjectPage {
  base: string
  durable: boolean
  total: number
  offset: number
  items: {
    objectId: string, appearanceId: string, clipId: string, sourceId: string,
    confirmed: boolean, kind: string, layerKind: string, field: string,
    start: number, end: number, visits: Span[], coverage?: Coverage, track: number, protected: boolean,
    hidden: boolean, text?: string, original?: string, risks: Fields[],
    observation?: { frame: number, state: 'outside' | 'gap' | 'hidden' | 'present',
      rect?: number[], quad?: number[][], tracking?: Fields },
  }[]
}
export interface FrameRequest {
  frames: number[]
  width?: number
  base?: string
  original?: boolean
}
export interface FrameManifest {
  base: string
  frameRate: {num: number, den: number}
  width: number
  height: number
  original: boolean
  requested: number
  rendered: number
  images: {frame: number, file: string}[]
}
export type Edit = { op: 'set', id: string, values: Fields, t?: number, key?: boolean }
export type Check = { frame: number, expect?: 'changed' | 'same' | 'inspect', area?: Rect }
export interface TextSegment { op: 'setTextSpan', id: string, range: Span, text: string }
export interface Candidate { targets: string[], ops?: (Edit | TextSegment)[] }
export interface Task {
  schema: typeof TASK
  requirements: {
    base: string, version: number, intent: string, scope: Span,
    source: 'selection' | 'list' | 'search' | 'inferred',
    targets: ({
      id: string, range?: Span, scope?: 'appearance', before?: Fields,
      values: {text: string, replacement?: never} | {replacement: string, text?: never}
    } | {
      id: string, range: Span, scope: 'segment', before?: Fields,
      values: {text: string, replacement?: never}
    })[],
    preserve?: string[], exclude?: string[], uncertain?: string[], checks?: Check[],
    search?: {query: string, analyzed: Span[], unread?: Span[]},
    foreground?: {id: string, range: Span, area: [number, number, number, number]}[],
  }
  candidate?: Candidate
  budget?: number
  probes?: number[]
}
type Rect = [number, number, number, number]
export interface RangeChanges {
  changedFrames: number
  pixels: number
  first: number | null
  last: number | null
  worstFrame: number | null
  worstPixels: number
}
export interface RangeAudit {
  before: string
  after: string
  range: Span
  frames: number
  same: boolean
  total: RangeChanges
  area?: Rect
  inside?: RangeChanges
  outside?: RangeChanges
}
export interface FollowAudit extends RangeAudit {
  layer: string
  allowed: Rect
  areas: Rect[]
  windows: RangeChanges[]
  outside: RangeChanges
  unmapped: Span[]
  partial: Span[]
}
export interface CandidateScope {
  frame?: number
  ordinal?: number
  anchor?: string
  exclude?: string[]
  skip?: Span[]
  budget?: number
  probes?: number[]
  evidence?: boolean
  graphics?: boolean
  all?: boolean
  offset?: number
  focus?: string
}
type SearchStatus = 'candidate' | 'review' | 'excluded' | 'protected'
export interface CandidateReport {
  base: string
  offset: number
  total: number
  evidence?: {
    packet: { key: string, frames: number[], targets: { target: number, shots: number[], available: Span[] }[] }
    bindings: { target: number, id: string, event: number }[]
    pending: number
    network: false
    sheet?: { frames: number, width: number, height: number, bytes: number }
    sequence?: {bytes: number, checked: MediaCheck}
    recording?: { status: 'ok' | 'declined' | 'timeout' | 'budget' | 'offline', key: string,
      decisions: { target: number, verdict: 'include' | 'exclude' | 'unsure', reason: string }[],
      requestFrames: number[], usage: Fields | null }
  }
  items: { id: string, appearanceId: string, kind: string, object: string, text: string,
    original: string, range: Span, visits: Span[], editable: boolean, exact: boolean,
    replacement?: string, status: SearchStatus, reason: string,
    events: { n: number | null, range: Span, observed: Span[], available: Span[],
      frame: number | null, reverse: boolean, status: SearchStatus, reason: string }[] }[]
  context: { network: false, budget: number, samples: number[], unplanned: number,
    visits: number, order: number, matches: number, indexed: number, unindexed: number,
    outdated: number, pending: number, observed: { clip: string, text: string, range: Span,
      frame: number, linked: string | null, needsReview: boolean }[] }
}
type Corners = [Point, Point, Point, Point]
export type ExampleSearch = Pick<CandidateScope,'ordinal'|'skip'|'budget'|'probes'|'evidence'> & {
  motion?: {key: string, windows: {target: number, range: Span, rect: Rect}[]}
  example: {clip: string, t: number, search: Span, read?: boolean, extraReads?: number, limit?: number} &
    ({quad: Corners, rect?: never} | {rect: Rect, quad?: never})
}
export interface ExampleReport extends Pick<CandidateReport, 'base'|'offset'|'total'> {
  evidence?: NonNullable<CandidateReport['evidence']> & {packet: {
    sequence?: {frames: number, rate: [number, number], size: Point, audio: false,
      segments: {target: number, source: Span, output: Span, crop: Rect, size: Point}[]}
  }}
  items: {id: string, kind: 'observation', editable: false, status: 'review',
    events: {n: number, shot: number, frame: number, range: Span, available: Span[], observed: Span[],
      status: SearchStatus, reason: string, quad: Corners, similarity: number, layers: string[],
      reading: {text: string, confidence: number | null, matches: boolean, support: number, conflict: boolean,
        reliable: boolean, samples: {frame: number, quad: Corners, text: string, confidence: number | null,
          reliable: boolean, windows?: Fields}[]} | null}[]}[]
  context: Pick<CandidateReport['context'],'network'|'budget'|'samples'|'unplanned'|'visits'|'order'> & {
    example: {clip: string, t: number, source: string, quad: Corners, pictures: Record<string, Corners>}
    checks: {shot: number, range: Span, frame: number, hit: boolean, split: boolean}[]
    unsearched: Span[]
    unsampled: Span[]
    skipped: Span[]
    elapsedMs: number
    reader: {requested: boolean, backend: 'CPU'|'Windows'|null, error: string|null,
      count: number, elapsedMs: number, extra: number[]}
  }
}
export interface MediaCheck {
  range: Span
  frames: number
  width: number
  height: number
  fps: number
  seconds: number
  audio: boolean
  audioSeconds: number | null
  audioOffset: number | null
  content: {
    metric: 'block-rgb-mae-8'
    grid: [number, number]
    samples: {frame: number, timeline: number, mean: number, peak: number}[]
    unchecked: number
  }
}
export interface VersionResult {
  index: number
  name: string
  state: 'pending' | 'failed' | 'exported' | 'reused' | 'kept'
  file: string
  report: string
  error: string | null
  warnings: string[]
  editable: boolean
  reused: boolean
  encoder?: string
  quality?: number
  project?: string
  projectSha256?: string
  projectReused?: boolean
  output?: MediaCheck & {sha256: string}
}
export type LocalSolve = {
  op: 'solve'
  id: string
  t: number
  change:
    | { task: 'subject', range: Span, preserve?: Span[] }
    | { task: 'subject', reach: 'nearby' }
    | { task: 'reveal', range: Span, preserve?: Span[], reference: number, opposite?: number, still?: number }
    | { task: 'reveal', range: Span, preserve?: Span[], remove: true }
}
export interface SolvePlan {
  id: string
  base: string
  task: 'subject' | 'reveal'
  t: number
  range: Span
  mayChange: Span[]
  preserved: Span[]
  rect: Rect
  stopOn?: string[]
  sampleRange?: Span
  replace?: Span[]
  sourceRange?: Span
  matte?: Span[]
  sharedPlate?: boolean
  anchor?: number
  previousAnchor?: number | null
  nextAnchor?: number | null
}
type SampleGroup = { rgba: [number, number, number, number], pixels: number }
export interface RepairSamples {
  frame: number
  sourceFrame: number
  crop: Rect
  observedPixels: number
  sampledArea: number
  still: number | null
  through?: { opacity: number, weight: number, pixels: number, lumaPixels?: number } | null
  samples: { space: 'source', width: number, height: number, spatial: SampleGroup, neighbor: SampleGroup, still: SampleGroup }
}
interface ReviewStop {
  kind: string
  reason: string
  t: number
  start: number
  end: number
  rect: Rect
  score: number
}
export interface ResultInspection {
  id: string
  range: Span
  total: number
  checked: number
  unseen: Span[]
  stops: ReviewStop[]
  outside: ReviewStop[]
  repair: { range: Span, fadeRange: Span, reference: number, reason: string, canMatchFade: boolean } | null
  measurements: { t: number, source: number | null, residual: number | null, erased: number,
    applied: number, texture: [number, number, number], shapeJump?: number,
    samples?: { observedPixels: number, sampledArea: number, risk: number } }[]
  comparison: 'withoutLayer/erase/composite'
}
export interface TaskReport {
  schema: typeof TASK
  file?: string
  base: string
  version: number
  status: 'ready' | 'review' | 'blocked'
  ok: boolean
  taskId?: string
  task?: Task
  scope: Span
  scopeCoverage: {total: number, checked: number, complete: boolean, untested: Span[]}
  requirementKey?: string
  intent?: string
  sampling: 'per_visit'
  spans: Span[]
  targets: {
    id: string, state: 'already' | 'matched' | 'missed' | 'mismatch', fields: string[],
    range: Span, visits: Span[], affected: Span[], sampleCount: number,
    kind: 'text' | 'graphic', planned: boolean, gaps: Span[], unchecked: Span[],
    resultId?: string | null, preserved?: Span[],
    coverage: {range: Span, state: 'changed' | 'unseen' | 'unknown' | 'unsampled' | 'preserve', checked: number[], untested: Span[]}[],
    proofs: {id: string, frame: number, pixels: number | null, rect: number[] | null, reason?: string}[],
  }[]
  issues: {code: string, label: string, frame?: number, id?: string, field?: string}[]
  risks: {code: string, id: string, range: Span, level: string, action: string}[]
  samples: {
    frame: number, codes: string[], inTarget: boolean, expected: 'changed' | 'same' | 'inspect',
    pixels?: number, peak?: number, rect?: number[] | null, outside?: number | null,
    status?: string, before?: Span, after?: Span,
  }[]
  uniqueFrames: number
  ruleCount: number
  riskCount: number
  groups?: {id: string, spans: Span[], objects: string[], selected?: boolean}[]
  draft?: string
  canAcceptSelection: boolean
  quality: 'human_review'
  cost: {comparisons: number, reusedFrames: number, elapsedMs: number}
}
export interface Search {
  base: string
  total: number
  offset: number
  items: {id: string, appearanceId: string, kind: string, range: Span, visits: Span[], text: string, exact: boolean, editable: boolean}[]
}
interface ToolResult {
  content: {type: string, text?: string, data?: string}[]
  structuredContent?: unknown
  isError?: boolean
}
export class FrameweftError extends Error {}
const executable = () => process.env.FRAMEWEFT_CLI || 'fw'
function encode(data: unknown): string {
  return JSON.stringify(data, (_, value) => {
    if (typeof value === 'number' && !Number.isFinite(value)) throw new TypeError('Expected a finite number')
    return value
  })
}

/** The CLI reopens the file on each call. A failed goal is a report, not a transport error. */
export type RecutDecision = {
  /** `design` places the old primary line and one caption or graphic on a rebuilt plane. */
  action: 'pending' | 'inherit' | 'keep' | 'skip' | 'reject' | 'design'
  candidate?: number
  range?: [number, number]
  at?: number
  rect?: [number, number, number, number]
  text?: string
  original?: string
  existing?: string
  /** `relative` and `fit` carry a caption. Choose `graphic` for one still or stroke. */
  layout?: 'relative' | 'fit' | 'graphic'
  /** Opt in to balanced wrapping on a newly inherited title or caption. */
  balanceLines?: 2 | 3
}
export type RecutRequest = {
  schema: 'frameweft.recut/1'
  origin: string
  base: string
  key: string
  sourceId: string
  targetId: string
  decisions: Record<string, RecutDecision>
  templates: {oldRange: [number,number], recipe: Fields, words?: Record<number,string>, media?: Record<number,string>}[]
  language: { locales: string[], terms?: boolean, voices?: boolean }
  relations: boolean
  neighbors: boolean
  /** Allow a digest-checked image reference from the old project if absent here. */
  linkImages?: boolean
}
export type RecutShot = {
  oldRange: [number,number] | null
  newRange: [number,number] | null
  oldUvToNewUv: number[] | null
  status: 'matched' | 'review' | 'deleted' | 'added'
  score: number | null
  margin: number | null
  appearanceScore: number | null
  motionAgreement: number | null
  registered: boolean
  timeStatus: 'aligned' | 'partial' | 'unknown'
  timePairs: [number,number][]
  candidates?: RecutShot[]
}
export type RecutPreview = {
  schema: 'frameweft.recut/1'
  status: 'conflict' | 'partial' | 'review'
  summary: Record<string,number>
  rows: (Fields & {id:string, status:string, detail:string, field?:string,
    targetId?:string, targets?:string[], range:[number,number] | null, at:number | null,
    work?: {placement:'kept' | 'existingPlane' | 'previousTrial' | 'recipe' | 'title' | 'newCut',
      reworded:boolean, checkedFrames:number, otherRanges:[number,number][]},
    proof?: Fields & {status:string, layout?:{requestedSize:number,
      alternatives?: {balanceLines:2 | 3, frame:number, wrapped:string, size:number,
        emPx:[number,number,number], bounds:[number,number,number,number], notes:string[]}[],
      samples:(
      {frame:number, size:number, emPx:[number,number,number], lines:number,
        bounds:[number,number,number,number], notes:string[], compression:number} |
      {frame:number, error:string})[]}},
    design?: {placed:boolean, report:Fields}})[]
  reusedLayers: string[]
  rewordedLayers: string[]
  changed: boolean
  token: string
}
export type RecutReport = {
  schema: 'frameweft.recut/1'
  request: RecutRequest
  shots: RecutShot[]
  exclusions: [string,string][]
  locales: string[]
  invalidated: string[]
  rows: (Fields & {id:string, kind:string, label:string, status:string, detail:string,
    text:string | null, original:string | null, objectId:string | null, objectKind:string | null,
    bindOnly:boolean, projected:boolean, field?:string, options:RecutShot[],
    oldRange:[number,number], oldAt:number, oldRect:[number,number,number,number] | null,
    range:[number,number] | null, at:number | null, rect:[number,number,number,number] | null, graphic?:'lift'|'remove'|'replace',
    design?: {supported:boolean, reason?:string, text:string, kept:boolean, caption?:Fields, graphic?:Fields}})[]
  preview?: RecutPreview
  resume?: RecutRequest
  continuation?: {
    from:string, base:string, retained:string[], pending:string[],
    edited:{id:string, targetId:string, before:string, current:string, range:[number,number]}[]
  }
  revision?: string
}
export class Cli {
  readonly project: string
  readonly exe: string
  constructor(project: string, exe = executable()) {
    this.project = resolve(project)
    this.exe = exe
  }
  run<T = Fields>(command: string, args: string[] = [], data?: unknown, timeout = 180_000, allowPartial = false): T {
    const result = spawnSync(this.exe, [command, this.project, ...args], {
      input: data === undefined ? '' : encode(data), encoding: 'utf8', windowsHide: true,
      timeout, maxBuffer: 64 * 1024 * 1024,
    })
    if (result.error) throw result.error
    const report = command.startsWith('workflow') || (command === 'batch' && allowPartial)
    if (result.status !== 0 && !(report && result.status === 2))
      throw new FrameweftError(result.stderr.trim() || result.stdout.trim() || 'fw failed')
    return JSON.parse(result.stdout)
  }
  locate(query: string, frame?: number, offset = 0): Search {
    const args = [query, '--offset', String(offset)]
    if (frame !== undefined) args.push('--frame', String(frame))
    return this.run<Search>('locate', args)
  }
  objects({id, scope, frame, offset = 0}: ObjectQuery = {}): ObjectPage {
    const args = id === undefined ? [] : [id, scope ?? 'appearance']
    if (frame !== undefined) args.push('--frame', String(frame))
    return this.run<ObjectPage>('objects', [...args, '--offset', String(offset)])
  }
  objectPair(first: string, second: string) {
    return this.run<{base: string, same: boolean, excluded: boolean}>('object-pair', [first,second])
  }
  setObjectExclusion(ids: [string,string], base: string, excluded: boolean, output: string) {
    return this.run<{revision: string, id: string, effects: Fields[]}>(
      'edit', ['-', output], {op:'setObjectExclusion', ids, base, excluded})
  }
  /** Local only. This project is the new cut. Approval requires a matching preview token. */
  recut(previous: string, request: RecutRequest | Partial<Pick<RecutRequest,'sourceId'|'targetId'|'templates'>> = {},
        save?: {output:string, accept:string}, timeout = 600_000): RecutReport {
    return this.run<RecutReport>('recut', [previous, '-', ...(save ? [save.output, '--accept', save.accept] : [])], request, timeout)
  }
  /** Compare previews against the same new cut. Save the chosen request separately with recut(). */
  recutTrials(previous: string, requests: RecutRequest[], timeout = 600_000) {
    return this.run<(RecutPreview & {elapsedMs:number})[]>('recut', [previous, '-'], requests, timeout)
  }
  /** Read-only. Refresh target links after edits to an accepted cut. */
  recutAfter(previous: string, accepted: string, receipt: RecutReport | RecutRequest, timeout = 600_000) {
    return this.run<RecutReport>('recut', [previous, '-', '--after', accepted], receipt, timeout)
  }
  /** Local only. Saves a new project only for a ready report and explicit output path. */
  reviewSpan(command: TextSpan, output?: string): SpanReview {
    return this.run<SpanReview>('span-review', ['-', ...(output ? [output] : [])], {...command, op:'setTextSpan'})
  }
  frames(request: FrameRequest, output: string, timeout = 180_000): FrameManifest {
    return this.run<FrameManifest>('frames', ['-', output], request, timeout)
  }
  surface<M extends SurfaceMode = 'result'>(id: string, frame: number, output: string, mode?: M, bound = 960) {
    return this.run<SurfaceResult<M>>('surface-view', [id, String(frame), output, mode ?? 'result', String(bound)])
  }
  continuity(id: string, timeout = 600_000) {
    return this.run<Continuity>('continuity', [id], undefined, timeout)
  }
  readLine(id: string, frame: number, quad: Point[]) {
    return this.run<LineReading>('read-line', [id, String(frame), '--quad', JSON.stringify(quad)])
  }
  surfaceMap(id: string, query: PointQuery) {
    return this.run<PointReport>('surface-map', [id, '-'], query)
  }
  auditRange(after: string, range: Span, area?: Rect, timeout = 600_000): RangeAudit {
    return this.run<RangeAudit>('audit', [after, '--range', ...range.map(String), ...(area ?? []).map(String)], undefined, timeout)
  }
  auditFollow(after: string, range: Span, layer: string, allowed: Rect, windows: Rect[], timeout = 600_000) {
    return this.run<FollowAudit>('audit', [after, '--range', ...range.map(String), '--follow', layer, '-'], { allowed, windows }, timeout)
  }
  candidates(query: string, scope: ExampleSearch, files?: {sheet?: string, reply?: string, sequence?: string}): ExampleReport
  candidates(query: string, scope?: CandidateScope, files?: {sheet?: string, reply?: string}): CandidateReport
  candidates(query: string, scope: CandidateScope | ExampleSearch = {}, files: { sheet?: string, reply?: string, sequence?: string } = {}) {
    const args = ['-', ...(files.sheet ? ['--sheet', files.sheet] : []), ...(files.sequence ? ['--sequence', files.sequence] : []),
      ...(files.reply ? ['--reply', files.reply] : [])]
    return this.run<CandidateReport | ExampleReport>('candidates', args, { query, ...scope })
  }
  exportRange(output: string, range: Span, crf = 18, fast = false, timeout = 600_000) {
    return this.run<{frames: number, file: string, encoder: string, output: MediaCheck}>('export',
      [output, String(crf), '--range', ...range.map(String), ...(fast ? ['--fast'] : [])], undefined, timeout)
  }
  /** One-based row selection. A partial result includes the failed rows and their errors. */
  batch(folder: string, table = '-', options: {
    rows?: number[], retry?: string, quality?: number, editable?: boolean, fast?: boolean
  } = {}, timeout = 1_800_000): VersionResult[] {
    const args = [table, folder, '--quality', String(options.quality ?? 18)]
    if (options.rows !== undefined) args.push('--rows', options.rows.join(','))
    if (options.retry !== undefined) args.push('--retry', options.retry)
    if (options.editable) args.push('--editable')
    if (options.fast) args.push('--fast')
    return this.run<VersionResult[]>('batch', args, undefined, timeout, true)
  }
  solvePlan(operation: LocalSolve) {
    return this.run<SolvePlan>('solve-plan', ['-'], operation)
  }
  inspectResult(layer: string, interval?: Span) {
    return this.run<ResultInspection>('inspect-result', [layer, ...(interval ?? []).map(String)], undefined, 600_000)
  }
  repairSamples(layer: string, frame: number, output: string) {
    return this.run<RepairSamples>('repair', [layer, String(frame), output, '--samples'])
  }
  /** Persist a candidate for inspection. Check status even when file is present. */
  forReview(plan: Task, output: string, repair = false, allFrames = false): TaskReport {
    return this.run<TaskReport>('workflow', ['-', output, '--for-review', ...(repair ? ['--repair'] : []), ...(allFrames ? ['--all-frames'] : [])], plan)
  }
  workflow(plan: Task, output?: string, repair = false, allFrames = false): TaskReport {
    return this.run<TaskReport>('workflow', ['-', ...(output ? [output] : []), ...(repair ? ['--repair'] : []), ...(allFrames ? ['--all-frames'] : [])], plan)
  }
  check(plan: Task, proposal: string, groups?: string[], allFrames = false): TaskReport {
    return this.run<TaskReport>('workflow-check', ['-', proposal, groups ? groups.join(',') : 'all', ...(allFrames ? ['--all-frames'] : [])], plan)
  }
}

interface Settings {
  exe?: string
  window?: Span
  outbox?: string
  timeout?: number
  handoff?: {task: string, proposal: string}
}
type Waiting = { resolve(value: unknown): void, reject(error: Error): void, timer: NodeJS.Timeout }

/** One local process per project. Use close() in a finally block.
 * The server processes requests in order. Submit only via an explicit tool call. */
export class Session {
  private child: ChildProcessByStdio<Writable, Readable, null>
  private timeout: number
  private next = 0
  private waiting = new Map<number, Waiting>()
  private closed = false
  server!: {protocolVersion: string, serverInfo: {name: string, version: string}}

  private constructor(project: string, settings: Settings) {
    this.timeout = settings.timeout ?? 180_000
    const args = ['mcp', resolve(project)]
    if (settings.window) args.push('--range', ...settings.window.map(String))
    if (settings.handoff) {
      if (settings.window) throw new FrameweftError('A scoped session cannot read a complete proposal')
      args.push('--task', resolve(settings.handoff.task), '--proposal', resolve(settings.handoff.proposal))
    }
    if (settings.outbox) args.push('--outbox', resolve(settings.outbox))
    const child = this.child = spawn(settings.exe ?? executable(), args, {
      stdio: ['pipe', 'pipe', 'ignore'], windowsHide: true,
    })
    const fail = (error: Error) => this.close(error)
    child.on('error', fail)
    child.stdin.on('error', fail)
    child.stdout.on('error', fail)
    child.on('close', () => fail(new FrameweftError('fw mcp closed the session')))
    createInterface({input: child.stdout, crlfDelay: Infinity}).on('line', line => {
      try {
        const msg = JSON.parse(line)
        if (msg.id === undefined) return
        const pending = this.waiting.get(msg.id)
        if (msg.jsonrpc !== '2.0' || !pending) throw new FrameweftError('Mismatched response')
        clearTimeout(pending.timer)
        this.waiting.delete(msg.id)
        if (msg.error) pending.reject(new FrameweftError(msg.error.message))
        else pending.resolve(msg.result)
      } catch (error) {
        fail(error instanceof Error ? error : new FrameweftError('Invalid response'))
      }
    })
  }

  static async open(project: string, settings: Settings = {}): Promise<Session> {
    const session = new Session(project, settings)
    try {
      session.server = await session.request('initialize', {
        protocolVersion: VERSION, capabilities: {}, clientInfo: {name: 'frameweft-typescript', version: '1'},
      })
      if (session.server.protocolVersion !== VERSION) throw new FrameweftError('Unsupported MCP version')
      session.send({method: 'notifications/initialized'})
      return session
    } catch (error) {
      session.close()
      throw error
    }
  }

  private send(data: Fields) {
    if (this.closed) throw new FrameweftError('Closed session')
    const line = encode({jsonrpc: '2.0', ...data}) + '\n'
    if (Buffer.byteLength(line) > 1_048_576) throw new FrameweftError('MCP message exceeds 1 MiB')
    this.child.stdin.write(line)
  }

  private request<T>(method: string, params: Fields): Promise<T> {
    const id = ++this.next
    this.send({id, method, params})
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => this.close(new FrameweftError(method + ' timed out')), this.timeout)
      this.waiting.set(id, {resolve: value => resolve(value as T), reject, timer})
    })
  }

  async tools(): Promise<{name: string, inputSchema: Fields}[]> {
    const result = await this.request<{tools: {name: string, inputSchema: Fields}[]}>('tools/list', {})
    return result.tools
  }

  async raw(name: string, args: Fields = {}): Promise<ToolResult> {
    const result = await this.request<ToolResult>('tools/call', {name, arguments: args})
    if (result.isError) throw new FrameweftError(result.content[0]?.text || 'Tool failed')
    return result
  }

  async call<T = Fields>(name: string, args: Fields = {}): Promise<T> {
    const result = await this.raw(name, args)
    return (result.structuredContent ?? result) as T
  }

  locate(query: string, frame?: number, offset = 0) {
    return this.call<Search>('locate_text', {query, frame, offset})
  }
  objects(query: ObjectQuery = {}) { return this.call<ObjectPage>('object_index', {...query}) }
  async bindTask(task: Omit<Task, 'candidate'>) {
    return (await this.call<{taskId: string}>('bind_task', {task})).taskId
  }
  reviewTask(taskId: string, options: {
    candidate?: Candidate, draft?: string, groups?: string[], probes?: number[], budget?: number, allFrames?: boolean
  } = {}) {
    return this.call<TaskReport>('review_task', {taskId, ...options})
  }
  /** Recheck the pair supplied at process startup, without submitting. */
  reviewHandoff(options: {groups?: string[], probes?: number[], budget?: number, allFrames?: boolean} = {}) {
    return this.call<TaskReport>('review_handoff', options)
  }
  /** Write the full pending proposal once to the host's configured outbox. */
  submit(draft: string) {
    return this.call<{submitted: string, status: 'pending_review'}>('submit_proposal', {draft})
  }

  continuity(id: string, draft?: string) {
    return this.call<Continuity>('continuity', {id, draft})
  }
  readLine(id: string, frame: number, quad: Point[], draft?: string) {
    return this.call<LineReading>('read_line', {id, frame, quad, draft})
  }
  surfaceMap(id: string, query: PointQuery, draft?: string) {
    return this.call<PointReport>('surface_map', {id, query, draft})
  }
  async surface<M extends SurfaceMode = 'result'>(id: string, frame: number, draft?: string, mode?: M) {
    const result = await this.raw('surface_view', {id, frame, draft, mode: mode ?? 'result'})
    const info = result.content.find(item => item.type === 'text')?.text
    const png = result.content.find(item => item.type === 'image')?.data
    if (!info || !png) throw new FrameweftError('Missing surface view')
    return {info: JSON.parse(info) as SurfaceResult<M>, png: Buffer.from(png,'base64')}
  }
  async frame(frame: number, draft?: string): Promise<Buffer> {
    const result = await this.raw('preview_frame', {frame, draft})
    const image = result.content.find(item => item.type === 'image')
    if (!image?.data) throw new FrameweftError('Missing preview')
    return Buffer.from(image.data, 'base64')
  }

  close(error: Error = new FrameweftError('Closed session')) {
    if (this.closed) return
    this.closed = true
    for (const item of this.waiting.values()) {
      clearTimeout(item.timer)
      item.reject(error)
    }
    if (this.waiting.size && this.child.exitCode === null) this.child.kill()
    this.waiting.clear()
    this.child.stdin.end()
  }
}
