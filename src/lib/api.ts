import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  AccountOverview,
  CustomProfile,
  ApplyResult,
  AuthOutcome,
  BackupManifest,
  Bootstrap,
  ChatMessage,
  ChatReply,
  ConfigFileStatus,
  ConnectionTestResult,
  ConsoleLaunch,
  ToolStatus,
  GroupInfo,
  KeyValidation,
  LineStatus,
  LoginCaptchaConfig,
  McpView,
  ParsedMcp,
  ModelCatalog,
  RemoteConfigView,
  RestoreResult,
  SecurityStatus,
  SkillView,
  StateView,
  SwitchResult,
  TestMcpResult,
  ToolInfo,
} from "./types";

export class ApiError extends Error {
  kind: string;
  detail?: string;
  constructor(kind: string, message: string, detail?: string) {
    super(message);
    this.kind = kind;
    this.detail = detail;
  }
}

export async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args ?? {});
  } catch (e) {
    if (e && typeof e === "object" && "message" in e) {
      const err = e as { kind?: string; message?: string; detail?: string };
      throw new ApiError(err.kind ?? "unknown", err.message ?? "操作失败", err.detail);
    }
    throw new ApiError("unknown", typeof e === "string" ? e : "操作失败，请重试");
  }
}

export const api = {
  getBootstrap: () => call<Bootstrap>("get_bootstrap"),
  getLoginCaptcha: () => call<LoginCaptchaConfig>("get_login_captcha"),
  loginAccount: (email: string, password: string, turnstileToken?: string | null) =>
    call<AuthOutcome>("login_account", { email, password, turnstile_token: turnstileToken ?? null }),
  login2fa: (temp_token: string, code: string) =>
    call<AuthOutcome>("login_2fa", { temp_token, code }),
  pasteKey: (key: string) => call<KeyValidation>("paste_key", { key }),
  refreshModels: () => call<KeyValidation>("refresh_models"),
  logoutAccount: () => call<StateView>("logout_account"),
  clearAllData: () => call<StateView>("clear_all_data"),
  resetOnboarding: () => call<StateView>("reset_onboarding"),
  listGroups: () => call<GroupInfo[]>("list_groups"),
  switchGroup: (group_id: number, apply_configs: boolean, acknowledge_drift: boolean) =>
    call<SwitchResult>("switch_group", { group_id, apply_configs, acknowledge_drift }),
  selectModel: (model: string, apply_configs: boolean, acknowledge_drift: boolean) =>
    call<ApplyResult | null>("select_model", { model, apply_configs, acknowledge_drift }),
  applyConfigs: (tools: string[], acknowledge_drift: boolean) =>
    call<ApplyResult>("apply_configs", { tools, acknowledge_drift }),
  getConfigStatus: () => call<ConfigFileStatus[]>("get_config_status"),
  testConnection: () => call<ConnectionTestResult>("test_connection"),
  detectTools: () => call<ToolInfo[]>("detect_tools"),
  runInstall: (tool_id: string) => call<void>("run_install", { tool_id }),
  listBackups: () => call<BackupManifest[]>("list_backups"),
  restoreBackup: (id: string, remove_created: boolean) =>
    call<RestoreResult>("restore_backup", { id, remove_created }),
  listSkills: () => call<SkillView[]>("list_skills"),
  installSkill: (slug: string) => call<SkillView[]>("install_skill", { slug }),
  setSkillEnabled: (slug: string, enabled: boolean) =>
    call<SkillView[]>("set_skill_enabled", { slug, enabled }),
  uninstallSkill: (slug: string) => call<SkillView[]>("uninstall_skill", { slug }),
  // name 为显示名（可中文），slug 为安全落盘目录名；后端应以 slug 建目录、name 展示
  addSkillCustom: (name: string, slug: string, content: string, targets: string[]) =>
    call<SkillView[]>("add_skill_custom", { name, slug, content, targets }),
  addSkillFile: (file_name: string, data: number[], targets: string[]) =>
    call<SkillView[]>("add_skill_file", { file_name, data, targets }),
  addSkillUrl: (url: string, targets: string[]) =>
    call<SkillView[]>("add_skill_url", { url, targets }),
  listMcp: () => call<McpView[]>("list_mcp"),
  setMcp: (id: string, target: "claude" | "codex", enabled: boolean) =>
    call<McpView[]>("set_mcp", { id, target, enabled }),
  parseMcpConfig: (text: string) => call<ParsedMcp[]>("parse_mcp_config", { text }),
  testMcpConnection: (command: string, args: string[], env: Record<string, string>) =>
    call<TestMcpResult>("test_mcp_connection", { command, args, env }),
  addMcp: (
    name: string,
    description: string,
    command: string,
    args: string[],
    env: Record<string, string>,
    targets: string[],
  ) => call<McpView[]>("add_mcp", { name, description, command, args, env, targets }),
  removeCustomMcp: (id: string) => call<McpView[]>("remove_custom_mcp", { id }),
  chatSupport: (messages: ChatMessage[]) => call<ChatReply>("chat_support", { messages }),
  getLineStatus: () => call<LineStatus>("get_line_status"),
  getModelCatalog: () => call<ModelCatalog>("get_model_catalog"),
  setZone: (zone: "official" | "custom") => call<StateView>("set_zone", { zone }),
  saveCustomProfile: (id: string | null, name: string, baseUrl: string, apiKey?: string | null) =>
    call<CustomProfile>("save_custom_profile", { id, name, base_url: baseUrl, api_key: apiKey ?? null }),
  deleteCustomProfile: (id: string) => call<StateView>("delete_custom_profile", { id }),
  selectCustomProfile: (id: string) => call<StateView>("select_custom_profile", { id }),
  refreshCustomModels: (id?: string | null) =>
    call<KeyValidation>("refresh_custom_models", { id: id ?? null }),
  testCustomProfile: (id: string) => call<ConnectionTestResult>("test_custom_profile", { id }),
  getRemoteConfig: () => call<RemoteConfigView>("get_remote_config"),
  refreshRemoteConfig: () => call<RemoteConfigView>("refresh_remote_config"),
  reportFrontendIntegrity: (hashes: Record<string, string>) =>
    call<boolean>("report_frontend_integrity", { hashes }),
  getSecurityStatus: () => call<SecurityStatus>("get_security_status"),
  getAccountOverview: () => call<AccountOverview>("get_account_overview"),
  buildConsoleLaunch: () => call<ConsoleLaunch>("build_console_launch"),
  getToolStatuses: () => call<ToolStatus[]>("get_tool_statuses"),
  probeTool: (id: string) => call<ToolInfo>("probe_tool", { id }),
  refreshSessionNow: () => call<boolean>("refresh_session_now"),
  openFolder: () => call<void>("open_folder"),
  openBackupFolder: (id: string) => call<void>("open_backup_folder", { id }),
};

export async function openExternal(url: string): Promise<void> {
  try {
    await openUrl(url);
  } catch {
    window.open(url, "_blank");
  }
}
