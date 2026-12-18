export interface GroupInfo {
  id?: number | null;
  name: string;
  description?: string | null;
  platform?: string | null;
  rateMultiplier?: number | null;
}

export interface AccountInfo {
  email: string;
  username: string;
  userId: number;
  createdAt?: string | null;
}

export interface KeyInfo {
  keyId?: number | null;
  name: string;
  masked: string;
  groupId?: number | null;
}

export interface KeyValidation {
  valid: boolean;
  models: string[];
  group?: GroupInfo | null;
  latencyMs: number;
  message: string;
}

export interface LoginCaptchaConfig {
  enabled: boolean;
  provider: "turnstile" | "unsupported" | "none" | string;
  siteKey?: string | null;
  message?: string | null;
}

export interface AuthOutcome {
  requires2fa: boolean;
  tempToken?: string | null;
  emailMasked?: string | null;
  account?: AccountInfo | null;
  key?: KeyInfo | null;
  groups: GroupInfo[];
  validation?: KeyValidation | null;
}

export interface InstallCommand {
  label: string;
  command: string;
}

export interface ToolInfo {
  id: string;
  name: string;
  installed: boolean;
  path?: string | null;
  version?: string | null;
  configDirExists: boolean;
  installCommands: InstallCommand[];
}

export interface FieldStatus {
  label: string;
  value: string;
  ok: boolean;
}

export interface ConfigFileStatus {
  tool: string;
  path: string;
  exists: boolean;
  configured: boolean;
  drift: boolean;
  parseError?: string | null;
  fields: FieldStatus[];
}

export interface FileResult {
  path: string;
  action: string;
  message: string;
}

export interface ConsoleLaunch {
  ok: boolean;
  url: string;
  sso: boolean;
  message: string;
}

export interface ToolSelection {
  claudeCode: boolean;
  codex: boolean;
}

export interface ApplyResult {
  backupId: string;
  files: FileResult[];
  tools: ToolSelection;
}

export interface RestoreResult {
  safetyBackupId: string;
  restoredFrom: string;
  files: FileResult[];
}

export interface BackupFileEntry {
  originalPath: string;
  backupName: string;
  existed: boolean;
  sha256?: string | null;
}

export interface BackupManifest {
  id: string;
  createdAt: string;
  reason: string;
  files: BackupFileEntry[];
}

export interface TestAttempt {
  ok: boolean;
  status?: number | null;
  ttfbMs: number;
  totalMs: number;
  error?: string | null;
}

export interface ConnectionTestResult {
  ok: boolean;
  modelCount: number;
  attempts: TestAttempt[];
  message: string;
}

export interface SkillView {
  slug: string;
  name: string;
  description: string;
  installed: boolean;
  enabled: boolean;
  custom: boolean;
  targets: string[];
}

export interface McpView {
  id: string;
  name: string;
  description: string;
  commandDisplay: string;
  command: string;
  args: string[];
  env: Record<string, string>;
  claude: boolean;
  codex: boolean;
  builtin: boolean;
}

export interface AccountOverview {
  status: string;
  balanceUsd?: number | null;
  todayCostUsd?: number | null;
  totalCostUsd?: number | null;
  todayRequests?: number | null;
  totalRequests?: number | null;
  todayTokens?: number | null;
  totalTokens?: number | null;
  email?: string | null;
  username?: string | null;
  userId?: number | null;
  createdAt?: string | null;
  note: string;
}

export interface CustomProfile {
  id: string;
  name: string;
  baseUrl: string;
  keyMasked: string;
  models: string[];
  currentModel?: string | null;
  createdAt?: string | null;
  updatedAt?: string | null;
}

export interface LineProbe {
  url: string;
  ok: boolean;
  status?: number | null;
  latencyMs?: number | null;
  error?: string | null;
}

export interface LineStatus {
  zone: "official" | "custom" | string;
  configured: boolean;
  connected: boolean;
  activeLine: string;
  primary: LineProbe;
  fallback?: LineProbe | null;
  message?: string | null;
}

export interface ModelCapabilities {
  chat?: boolean | null;
  imageGeneration?: boolean | null;
  vision?: boolean | null;
  video?: boolean | null;
  toolCalling?: boolean | null;
}

export interface ModelPricingInfo {
  billingMode?: string | null;
  inputPrice?: number | null;
  outputPrice?: number | null;
  perRequestPrice?: number | null;
  imageInputPrice?: number | null;
  imageOutputPrice?: number | null;
}

export interface ModelInfo {
  name: string;
  platform?: string | null;
  capabilities?: ModelCapabilities | null;
  contextLength?: number | null;
  maxOutputTokens?: number | null;
  pricing?: ModelPricingInfo | null;
  officialPricing?: ModelPricingInfo | null;
}

export interface ModelCatalogGroup {
  id: number;
  name: string;
  description?: string | null;
  platform?: string | null;
  rateMultiplier?: number | null;
  models: ModelInfo[];
}

export interface ModelCatalog {
  source: string;
  groups: ModelCatalogGroup[];
}

export interface StateView {
  onboarded: boolean;
  authMode?: string | null;
  accountEmail?: string | null;
  accountUserId?: number | null;
  keyId?: number | null;
  keyName?: string | null;
  keyMasked?: string | null;
  currentGroup?: GroupInfo | null;
  currentModel?: string | null;
  models: string[];
  tools: ToolSelection;
  hasSession: boolean;
  hasKey: boolean;
  zone: "official" | "custom" | string;
  customProfiles: CustomProfile[];
  customActiveId?: string | null;
  sessionExpired?: boolean;
  createdAt?: string | null;
  updatedAt?: string | null;
}

export interface Bootstrap {
  state: StateView;
  tools: ToolInfo[];
  version: string;
  consoleUrl: string;
  apiUrl: string;
  fallbackApiUrl: string;
  dataDir: string;
  backupsCount: number;
  remoteConfig: RemoteConfigView;
}

export interface SwitchResult {
  group?: GroupInfo | null;
  models: string[];
  defaultModel?: string | null;
  apply?: ApplyResult | null;
}

export interface ParsedMcp {
  name: string;
  command: string;
  args: string[];
  env: Record<string, string>;
}

export interface TestMcpResult {
  ok: boolean;
  message: string;
  serverName?: string | null;
  serverVersion?: string | null;
  elapsedMs: number;
}

export interface ChatMessage {
  role: "user" | "assistant";
  content: string;
}

export interface ChatReply {
  content: string;
  model: string;
}

export interface RemoteConfigView {
  seq: number;
  version?: string | null;
  minVersion?: string | null;
  updateBase: string;
  announcement?: string | null;
  announcementVersion?: string | null;
  groupRates: Record<string, number>;
  supportQuickQuestions: string[];
  supportModel?: string | null;
  antiDebug: boolean;
}

export interface SecurityStatus {
  debuggerDetected: boolean;
  antiDebugEnabled: boolean;
  pinningActive: boolean;
  localEncryption: boolean;
  integrityOk: boolean;
  exeSha256: string;
  warning?: string | null;
}

// ===== v1.0.7：多工具适配 =====

export interface ToolDef {
  id: string;
  name: string;
  purpose: string;
  support: "full" | "probe";
  binaries: string[];
  configPaths: string[];
  configDirs: string[];
  installCommands: { label: string; command: string }[];
  icon: string;
  accent: string;
}

export interface ToolStatus {
  id: string;
  name: string;
  purpose: string;
  icon: string;
  accent: string;
  status:
    | "not_installed"
    | "installed_unconfigured"
    | "configured_official"
    | "configured_custom"
    | "probe_only";
  canConfigure: boolean;
  /**
   * 以下为可选能力字段，与后端约定（旧后端不返回时前端按 canConfigure 兼容）：
   * - support: "full" 表示可一键配置，"probe" 表示仅检测；
   * - capabilities.configure: 是否可一键配置（优先级最高）；
   * - configureNote: 不可一键配置时给用户看的原因。
   * 前端不写死「仅检测」工具名单，一律按这些字段渲染入口。
   */
  support?: "full" | "probe" | string | null;
  capabilities?: {
    configure?: boolean | null;
    detect?: boolean | null;
  } | null;
  configureNote?: string | null;
  configPath: string;
  configDir: string;
  configExists : boolean;
  installed: boolean;
  installedPath?: string | null;
  version?: string | null;
  drift: boolean;
  parseError?: string | null;
  configured: boolean;
  sourceZone: "official" | "custom" | "none" | string;
  note?: string | null;
  installCommands: { label: string; command: string }[];
}
