// The daemon contract as the client sees it. Shapes follow `lumen-core` (camelCase serde).

export type AccessMode = 'read-only' | 'file-edits' | 'autopilot' | 'ask';

/** A project: a named folder the user added. */
export interface Workspace {
  id: string;
  name: string;
  folder: string;
}

export interface Session {
  id: string;
  title: string;
  pinned: boolean;
  /** idle, queued, running, waiting, partial, interrupted, completed, cancelled, failed, error… */
  status: string;
  workspace: string;
  updatedAt: number;
  workspaceId: string | null;
  accessMode: AccessMode;
}

export function isSessionActive(status: string): boolean {
  return status === 'running' || status === 'queued' || status === 'waiting';
}

/** A tool output or diff over the wire limit arrives shortened, with this reference to the rest. */
export interface Detail {
  digest: string;
  totalBytes: number;
  totalLines: number;
  shownBytes: number;
}

export interface Activity {
  kind: string;
  text: string;
  detail?: Detail;
}

export interface Message {
  id: string;
  role: 'user' | 'assistant' | string;
  text: string;
  activity: Activity[];
  /** Highest persisted event already folded into this message. */
  eventSeq: number;
  /** Highest event id in the store when the snapshot was read. */
  snapshotSeq?: number;
  /** Orchestra lanes' live text, by lane id. */
  live?: Record<string, string>;
}

export interface RunEvent {
  sessionId: string;
  /** Empty for session-level events, which are not persisted and carry no `seq`. */
  messageId: string;
  kind: string;
  text: string;
  seq?: number;
  detail?: Detail;
}

export type Provider = 'claude' | 'gpt' | 'antigravity' | 'ollama' | 'opencode' | 'cursor' | 'droid' | 'unleashedapi' | 'openaiapi' | 'anthropicapi' | 'googleapi';

export interface Account {
  id: string;
  name: string;
  provider: Provider;
}

/** One quota window as the official CLI reports it. */
export interface UsageWindow {
  group?: string;
  usedPercent: number;
  resetsAt: number;
  windowMinutes: number;
}

export interface AccountUsage {
  accountId: string;
  windows: UsageWindow[];
  updatedAt: number;
  /** Which official CLI reported it, such as "claude-cli". */
  source: string;
}

export interface ModelInfo {
  id: string;
  resolvedId?: string;
  name: string;
  description: string;
  efforts: string[];
  defaultEffort: string;
  isDefault: boolean;
}

export type AutoPolicy = 'budget' | 'default' | 'quality';

/** `send_message` options. `mode` is "auto", or Direct with an account. Orchestra runs by itself in Auto at Best quality. */
export interface RunOptions {
  mode: string;
  accountId?: string | null;
  model?: string | null;
  effort: string;
  autoPolicy?: AutoPolicy;
  accessMode?: AccessMode;
  autoReview?: boolean;
  attachments?: string[];
}

/** The daemon's routing decision, returned by `send_message` when the turn starts. */
export interface Plan {
  provider: Provider;
  accountId: string;
  model: string | null;
  effort: string;
  strategy: string;
  reason: string;
  partnerAccount: string | null;
}

/** How the client is linked to the daemon. Sent by the shell (or the test bridge). */
export type Connection =
  | { state: 'connecting' }
  | { state: 'connected' }
  | { state: 'reconnecting' }
  | { state: 'mismatch'; detail: string }
  | { state: 'failed'; detail: string };

/** One frame of the daemon's event stream, plus the shell's `lumen:connection`. */
export type Frame =
  | { event: 'lumen:run'; payload: RunEvent }
  | { event: 'lumen:connection'; payload: Connection }
  | { event: 'lumen:resync'; payload: unknown }
  | { event: string; payload: unknown };

/** `lumen_ipc::Client::call` reports a receipted command it could not confirm this way. */
export function unconfirmedId(error: string): string | null {
  return /^Cannot confirm command ([0-9a-f-]{36}):/.exec(error)?.[1] ?? null;
}

/** A newer signed release, from the shell's update check. */
export interface UpdateInfo {
  version: string;
  notes: string | null;
  /** False for the portable folder and the Linux package: they update from the release page. */
  installable: boolean;
  page: string;
}

/** `update_status`, answered by the desktop shell. */
export interface UpdateStatus {
  current: string;
  available: UpdateInfo | null;
  /** The version the last update replaced, when Lumen can go back to it. */
  previous: string | null;
  installable: boolean;
  /** A Go back that could not finish at startup; the current data was kept. */
  problem: string | null;
  /** Files a completed Go back moved aside: the newer data, kept for recovery. */
  kept?: string[] | null;
}

/** `repair`: what Repair Lumen checked and fixed. */
export interface RepairReport {
  database: { ok: boolean; detail: string | null; backup: string | null };
  recovered: number;
  accounts: { id: string; name: string; provider: Provider; installed: boolean; version: string | null; signedIn: boolean | null }[];
  tasks: { path: string; branch: string | null; changes: number | null; conversation: boolean }[];
  restored: number;
}

/** `account_cli`: the official app behind an account. */
export interface CliInfo {
  installed: boolean;
  version: string | null;
  inAppSignIn: boolean;
  /** Claude Code: when the account's one-year sign-in ends (ms), if Lumen made one. */
  signedInUntil?: number | null;
}

export interface OnboardingState {
  existing: boolean;
  setup: 'pending' | 'skipped' | 'completed';
  tour: 'pending' | 'skipped' | 'completed';
  revision: number;
}

export type OnboardingAction = 'skipSetup' | 'finishSetup' | 'skipTour' | 'finishTour';

export interface OnboardingAgent extends CliInfo {
  provider: Provider;
  accounts: { account: Account; signedIn: boolean | null }[];
}

/** `login_state`: a sign-in Lumen runs without a terminal. */
export interface SignIn {
  phase: 'starting' | 'browser' | 'code' | 'checking' | 'done' | 'failed' | 'cancelled';
  needsCode: boolean;
  hasLink: boolean;
  message: string | null;
}

/** The daemon's answer when Stop ended a turn before it started: nothing was recorded. */
export function isCancelled(error: unknown): boolean {
  const text = typeof error === 'string' ? error : error instanceof Error ? error.message : String(error);
  return text.trim() === 'Cancelled';
}

// Attention (M4): native questions and Gatekeeper approvals.

export interface QuestionOption {
  label: string;
  description: string;
}

export interface Question {
  id: string;
  header: string;
  question: string;
  options: QuestionOption[];
  multiSelect: boolean;
  /** The answer goes to the CLI only: never into the store, the DOM after sending, or logs. */
  secret: boolean;
  optional: boolean;
}

/** The `interaction` activity: what the agent is waiting for. */
export interface Interaction {
  id: string;
  questions: Question[];
  kind?: 'connector' | 'permission' | 'quota-fallback' | 'auto-choice' | 'project-checks';
  /** For project checks outside Autopilot: every command Lumen would run, one per line. */
  checks?: string[];
  /** For Auto's choice before a request runs: the facts the client words in the user's language. */
  autoChoice?: AutoChoice;
  /** For connectors: the question whose answer is Accept, Decline or Cancel. */
  actionId?: string;
  /** For a quota fallback: the facts the client words in the user's language. */
  quota?: {
    provider: Provider;
    account: string;
    toProvider: Provider;
    toAccount: string;
    model: string;
    effort: string;
    weaker: boolean;
  };
  /** For a connector's sign-in page: its origin, shown before opening it. */
  urlOrigin?: string;
  worker?: Worker | null;
}

/** The model and reasoning Auto chose for a request, shown before anything is sent. */
export interface AutoChoice {
  provider: Provider;
  account: string;
  accountId: string;
  model: string;
  modelName: string;
  effort: string;
  /** Auto adapted the choice to the user's earlier choices. */
  personalized: boolean;
  intelligence?: string;
  /** No available model meets the task's difficulty. */
  weaker: boolean;
  /** Why the previous answer could not be used, in the daemon's words. */
  problem?: string;
}

/** The `interaction-result` activity. Secret answers and connector answers are left out. */
export interface InteractionResult {
  id: string;
  answers: Record<string, string[]>;
  cancelled?: boolean;
  kind?: string;
}

export type Answers = Record<string, string[]>;

export interface Scope {
  sessionId: string;
  connectionId: string;
  provider: 'codex' | 'claude';
  providerSessionId: string;
  turnId: string;
}

export interface Worker {
  agent: string;
  taskId: string;
  task: string;
}

export type ApprovalStatus = 'pending' | 'approved' | 'rejected' | 'cancelled' | 'timedOut' | 'stale' | 'resolved';
export type ApprovalAction = 'approve' | 'reject' | 'cancel';

export interface ApprovalRequest {
  id: string;
  scope: Scope;
  providerItemId: string | null;
  kind: 'command' | 'fileChange' | 'tool' | 'unsupported';
  tool: string;
  command: string | null;
  cwd: string;
  reason: string | null;
  diffs: { path: string; diff: string }[];
  /** The provider's exact payload, shown as text only. */
  input: unknown;
  canApprove: boolean;
  unavailableReason: string | null;
  whitelistEligible: boolean;
  createdAtMs: number;
  expiresAtMs: number;
  status: ApprovalStatus;
  delivery: 'none' | 'ready' | 'sent' | 'uncertain';
  decision: ApprovalAction | null;
  decisionSource: string | null;
  note: string | null;
  worker?: Worker | null;
}

export interface ApprovalSession {
  scope: Scope;
  cwd: string;
  availability: { state: 'available'; version: string; evidence: string } | { state: 'unavailable'; reason: string };
  worker?: Worker | null;
}

export interface ApprovalSnapshot {
  requests: ApprovalRequest[];
  sessions: ApprovalSession[];
}

/** `lumen:gatekeeper` payloads. */
export type GatekeeperEvent = { changed: ApprovalRequest } | { session: ApprovalSession } | { resync: true };

export interface RewindPreview {
  files: string[];
  restorable: boolean;
  laterMessages: number;
}

/** What `gatekeeper_decide` accepts: the request's id and scope, never its content. */
export interface ApprovalDecision {
  requestId: string;
  scope: Scope;
  action: ApprovalAction;
  note: string | null;
}

/** Lumen Pro licence states, as the daemon decides them. `unverifiable` is not `expired`. */
export type LicenseState = 'free' | 'pro' | 'expired' | 'revoked' | 'unverifiable';

/**
 * What the user should know beyond the state: `record` (the licence record cannot be read),
 * `keychain` (the key is missing from the OS keychain), `detached` (this PC was removed in the
 * customer portal), `slot` (this PC may still count as one of the 4 until freed in the portal).
 */
export type LicenseProblem = 'record' | 'keychain' | 'detached' | 'slot';

/** `license_status`, `license_activate`, `license_deactivate` (`force` removes it from this PC only), `license_refresh` and `lumen:license`. */
export interface LicenseStatus {
  /** The 1.0 switch: false hides everything about Pro. */
  available: boolean;
  state: LicenseState;
  /** Pro features are on: the daemon's decision, never the client's. */
  active: boolean;
  /** The last four characters of the key, never the key. */
  keyHint: string | null;
  expiresAt: number | null;
  verifiedAt: number | null;
  checkedAt: number | null;
  /** Polar cannot be reached: Pro stays on until then. */
  offlineUntil: number | null;
  problem: LicenseProblem | null;
  purchaseUrl: string | null;
}
