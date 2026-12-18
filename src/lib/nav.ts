export type Page =
  | "overview"
  | "my_apis"
  | "config"
  | "groups"
  | "test"
  | "tools"
  | "skills"
  | "mcp"
  | "support"
  | "backups"
  | "settings";

export const PAGE_TITLES: Record<Page, string> = {
  overview: "状态总览",
  my_apis: "我的接口",
  config: "一键配置",
  groups: "分组与模型",
  test: "连接测试",
  tools: "工具检测",
  skills: "技能库",
  mcp: "MCP 管理",
  support: "智能客服",
  backups: "备份还原",
  settings: "设置",
};
