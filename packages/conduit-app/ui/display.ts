// Generated from Rust by the types test. Do not edit.
export type Action = { id: string, handle: Handle }
export type ClientRow = { id: string, name: string, state: string }
export type Control = "text"
  | "integer"
  | "number"
  | "boolean"
  | "null"
  | { "object": Array<Field> }
  | { "array": Field }
  | { "one-of": Array<Field> }
  | { "any-of": Array<Field> }
  | "selection"
export type Delay = { id: string, kind: string, subjects: Array<string>, expiry: string, state: string }
export type Diagnostic = { status: number, type: string, title: string, rule: string, tier: number | null, detail: string, retryAfter: number | null }
export type Entry = { field: number, value: Input }
export type EntryRef = { "action": Handle }
  | { "check": Handle }
export type Field = { handle: number, name: string, required: boolean, nullable: boolean, control: Control, limits: Array<Limits> }
export type Form = { handle: Handle, read: Read, root: Field }
export type Gap = { source: string, ids: Array<string>, cause: string }
export type Handle = string
export type Identity = { installation: string, admission: string, interface: string }
export type Input = { "text": string }
  | { "number": string }
  | { "boolean": boolean }
  | "null"
  | { "array": Array<Input> }
  | { "object": Array<Entry> }
  | { "alternative": Entry }
  | { "selection": Handle }
export type Issue = { identifier: string, closed: boolean, updatedAt: string }
export type Limits = { minimum: number | null, maximum: number | null, exclusiveMinimum: number | null, exclusiveMaximum: number | null, minItems: number | null, maxItems: number | null, uniqueItems: boolean, minLength: number | null, maxLength: number | null, pattern: string | null, format: string | null, enum: Array<string> | null, excludedPattern: string | null, exclusiveSets: Array<Array<string>> | null }
export type Local = { kind: string, rule: string, detail: string }
export type Missing = { read: Read, reason: Local }
export type Next = { generation: string, next: Handle }
export type ObjectRow = { kind: string, name: string, id: string, revision: string | null, template: boolean, state: string | null, owner: string | null, machine: string | null, running: string | null, isolation: string | null, selection: Handle | null }
export type Open = { generation: string, reference: string }
export type Outcome = { state: "succeeded", result: View }
  | { state: "accepted", result: { taskId: string } }
  | { state: "invalid", result: Diagnostic }
  | { state: "unauthenticated", result: Diagnostic }
  | { state: "frozen", result: Diagnostic }
  | { state: "paused", result: Diagnostic }
  | { state: "refused", result: Diagnostic }
  | { state: "conflict", result: Diagnostic }
  | { state: "unavailable", result: Diagnostic }
  | { state: "failed", result: Diagnostic }
  | { state: "unknown", result: Diagnostic }
  | { state: "local", result: Local }
export type Page = { page: "dashboard", generation: string, forms: Array<Form>, missing: Array<Missing>, report: Report }
  | { page: "read", generation: string, reference: string | null, report: Report }
  | { page: "records", generation: string, invocation: string | null, report: Report }
export type Read = "list"
  | "inspect"
  | "store-size"
  | "issues"
  | "issue"
export type Record = { source: string, id: string, time: string, invocation: string | null, attempt: string | null, interface: string | null, requester: string | null, approver: string | null, rule: string | null, outcome: string | null, reason: string | null }
export type Report = { actor: Identity, invocation: string | null, outcome: Outcome, needsChecking: number, check: Handle | null }
export type Selection = { generation: string, entry: EntryRef }
export type Submission = { generation: string, form: Handle, entries: Array<Entry> }
export type View = { view: "objects", data: { objects: Array<ObjectRow>, delays: Array<Delay> } }
  | { view: "inspection", data: { id: string, revision: string, state: string | null, delays: Array<Delay> } }
  | { view: "issues", data: Array<Issue> }
  | { view: "store", data: { bytes: string, threshold: string, warning: boolean } }
  | { view: "clients", data: Array<ClientRow> }
  | { view: "inbox", data: Array<Action> }
  | { view: "detail", data: { id: string, kind: string, expiry: string, state: string } }
  | { view: "records", data: { records: Array<Record>, gaps: Array<Gap>, complete: boolean, next: Handle | null } }
  | { view: "lookup", data: { invocation: string, attempt: string, outcome: string | null } }
