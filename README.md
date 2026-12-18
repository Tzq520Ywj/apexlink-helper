# 极衡助手 ApexLink Helper

极衡科技 ApexLink 的 Windows 桌面接入工具：一键把 Claude Code、Codex 等 AI 编程工具接入 API 中转站，不碰终端、不手改配置文件。

本项目以 MIT 许可证开源。**其他中转站可以直接拿去白标化**：复制一份品牌配置、改成自己的域名和名称，自己构建、自己分发，允许商用（条件见文末「许可证」）。

> 极衡官方默认域名为控制台 `api.jishuakeji.top`、接口 `ai.jishuakeji.top`（备用线路 `aiapi.jishuakeji.top`），仅作为默认示例。**第三方构建时必须把配置改成自己的域名**，否则你的用户会连到极衡的站点。

---

## 功能

| 模块 | 说明 |
| --- | --- |
| 账号接入 | 账号密码登录（支持站点的人机验证），自动创建/复用密钥；也可直接粘贴 `sk-` 密钥验证接入 |
| 官方区 / 我的接口 | 官方区走登录、分组、余额、智能客服；自定义区只填自己的接口地址与密钥做配置和连接测试，两边分开存、标明当前在用哪个 |
| 一键配置 | 勾选工具后一键写入配置，写入前自动备份，支持一键还原；合并写入，保留你原有的其它配置项 |
| 多工具适配 | Claude Code、Codex 等多款工具一键配置，另有若干工具仅检测安装状态（以界面实际显示为准） |
| 分组与模型 | 点选分组或模型即可切换，模型标注生图、看图、上下文、价格等能力信息，自动同步到已接入工具 |
| 余额与用量 | 登录后查看余额与用量 |
| 连接测试 | 对接口连测 3 次，显示状态码与耗时，不产生计费 |
| 工具检测 | 检测各工具是否安装、版本与路径，未安装给出官方安装命令 |
| 技能库 / MCP 管理 | 预置技能与常用 MCP，一键安装、启用/停用、移除，改前自动备份 |
| 智能客服 | 内置客服页，用你自己的密钥额度调用模型答疑 |
| 远程配置与自动更新 | 可选：远程配置热更新（签名校验）与客户端自动更新（Tauri updater 签名），第三方可生成自己的签名密钥，见下文 |
| 备份还原 | 每次改配置前的原文件快照，可在界面里查看与还原 |
| 界面 | 液态玻璃风格，黑白双主题（默认跟随系统） |

---

## 自助配置（白标化）

品牌与站点信息集中在根目录的 `brand.config.json`。**这个文件不进仓库**（已被 `.gitignore` 忽略），仓库里只有占位示例 `brand.config.example.json`。自助配置三步：

```powershell
Copy-Item brand.config.example.json brand.config.json
# 然后用编辑器打开 brand.config.json，逐项改成自己的
```

也可以用环境变量 `APEXLINK_BRAND_CONFIG` 指向任意路径的配置文件，构建时优先读取它。两个文件都没有时，构建脚本自动回退到 `brand.config.example.json`（占位域名 `example.com`），保证公开仓库能干净构建——但那样构建出的程序连的是占位域名，不能直接分发给用户。

### 字段逐个说明

`brand` 段（品牌外观）：

| 字段 | 说明 | 示例 |
| --- | --- | --- |
| `brand.productName` | 产品中文名，界面与窗口标题显示 | `极衡助手` |
| `brand.productNameEn` | 产品英文名 | `ApexLink Helper` |
| `brand.companyName` | 公司/站点名称 | `极衡科技` |
| `brand.officialZoneLabel` | 官方区在界面上的标签文字 | `极衡官方` |
| `brand.supportName` | 智能客服的显示名称 | `智能客服` |
| `brand.defaultSupportModel` | 智能客服默认调用的模型名（须是你站点分组里可用的模型） | `gpt-4o-mini` |
| `brand.logoMark` | 标志小图路径（放在 `public/` 下，以 `/` 开头） | `/apexlink-mark.svg` |
| `brand.logoHorizontal` | 横版标志路径 | `/apexlink-horizontal.svg` |
| `brand.mascotBlack` | 吉祥物图（浅色主题用黑色版） | `/mascot-black.png` |
| `brand.mascotWhite` | 吉祥物图（深色主题用白色版） | `/mascot-white.png` |

`endpoints` 段（站点地址，第三方必须全部改成自己的）：

| 字段 | 说明 | 极衡官方示例（第三方请替换） |
| --- | --- | --- |
| `endpoints.consoleHost` | 控制台域名（不带协议头），登录、分组、余额等接口走这里 | `api.jishuakeji.top` |
| `endpoints.apiHost` | 接口域名（不带协议头），写入各工具配置的地址 | `ai.jishuakeji.top` |
| `endpoints.fallbackApiHost` | 备用接口域名，主线路连不上时自动切换重试；没有备用线路可填与主线路相同 | `aiapi.jishuakeji.top` |
| `endpoints.updatePath` | 更新文件在站点上的路径前缀 | `/apexlink-helper` |
| `endpoints.remoteConfigUrl` | 远程配置热更新文件完整地址（HTTPS） | `https://api.jishuakeji.top/apexlink-helper/config-signed.json` |
| `endpoints.updaterUrl` | 客户端自动更新清单完整地址（HTTPS） | `https://api.jishuakeji.top/apexlink-helper/updater.json` |

`security` 段（可选加固，留空也能构建和运行）：

| 字段 | 说明 |
| --- | --- |
| `security.configSigningPublicKeyHex` | 远程配置签名公钥（Ed25519，32 字节十六进制）。留空表示不启用远程配置热更新；启用时填**你自己**生成的公钥，私钥只存你本机、绝不进仓库 |
| `security.requestSigningSaltHex` | 客户端请求签名盐值（32 字节十六进制）。如你的服务端要校验请求签名，生成一串自己的随机值填入并在服务端配同一串；不要沿用别人的 |

示例文件 `brand.config.example.json` 中域名均为 `example.com` 占位、`security` 段为空，可直接复制改名后逐项替换。

### 还要一并改的（不在 brand.config.json 里）

白标分发前请再核对这几处，它们在 `src-tauri/tauri.conf.json` 里：

- `productName`、`identifier`（应用唯一标识，建议改成你自己的反域名格式）、窗口标题、安装包描述；
- `plugins.updater.endpoints`：改成你自己的 `updater.json` 地址；
- `plugins.updater.pubkey`：换成你自己生成的更新签名公钥（见下文），或不用自动更新时关闭 `bundle.createUpdaterArtifacts`；
- `src-tauri/icons/` 下的图标与 `public/` 下的标志、吉祥物图，换成你自己的素材。

---

## 自助构建

### 环境要求

- Windows 10 / 11（本项目为 Windows 桌面应用，NSIS 安装包）
- Node.js ≥ 18（推荐 20 LTS）
- Rust stable（MSVC 工具链，用 rustup 安装）
- Microsoft C++ Build Tools（Visual Studio 构建工具，含 Windows SDK）
- WebView2 运行时（Windows 11 自带，Windows 10 一般也已预装）

### 构建步骤

```powershell
npm install          # 首次安装依赖；已有 package-lock.json 时也可用 npm ci
npm run tauri:build  # 构建前端 + Rust 后端并打包
```

开发调试用 `npm run tauri dev`。只构建前端用 `npm run build`。

### 产物位置

| 产物 | 路径 |
| --- | --- |
| NSIS 安装包（当前用户安装，无需管理员权限） | `src-tauri/target/release/bundle/nsis/<产品名>_<版本>_x64-setup.exe` |
| 可执行文件 | `src-tauri/target/release/apexlink-helper.exe` |
| 更新签名文件（启用签名构建时） | 安装包同目录下的 `.sig` 文件 |

注意：官方构建需要本地自备 `brand.config.json`（真实配置不进仓库，见上文）。没有这个文件时构建会回退到占位示例配置，能出包但连的是 `example.com`。

---

## GitHub Actions 构建

仓库自带 `.github/workflows/build-windows.yml`：推送到 `main`、打 `v*` 标签、发 Pull Request 或在 Actions 页手动触发时，自动在 `windows-latest` 上装 Node 20 与 Rust、执行 `npm ci`、构建 NSIS 安装包并上传为 artifact（在对应运行记录页下载 `windows-nsis-installer`）。

两个可选的仓库 Secrets（Settings → Secrets and variables → Actions）：

| Secret | 用途 | 不配置时 |
| --- | --- | --- |
| `BRAND_CONFIG_JSON` | 把你的 `brand.config.json` 全文存进去，构建时写回本地，出正式品牌包 | 用 `brand.config.example.json` 占位配置兜底构建 |
| `TAURI_SIGNING_PRIVATE_KEY`（及可选的 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`） | 客户端自动更新的签名私钥，构建时生成 `.sig` 签名产物 | 自动关闭 updater 签名产物，只出安装包，构建不报错 |

也就是说，**Fork 后什么都不配也能在 Actions 里构建出安装包**；要出自己品牌的正式包，再补上面两个 Secret。

---

## 更新签名（第三方可选）

自动更新签名对第三方是可选的：不用自动更新就什么都不用配（本地构建时把 `src-tauri/tauri.conf.json` 里的 `bundle.createUpdaterArtifacts` 改为 `false`，或用 Actions 的无私钥模式）。要用自己的自动更新，生成你自己的签名密钥对：

```powershell
npm run tauri signer generate -- -w "$env:USERPROFILE\.tauri\my-helper.key"
```

- 生成的 `.key` 是**私钥**：只存你本机离线目录或 CI Secrets（`TAURI_SIGNING_PRIVATE_KEY`），**绝不进仓库、绝不发给任何人**；`.gitignore` 已默认忽略 `*.key`。
- 生成的 `.key.pub` 是公钥：把其内容填进 `src-tauri/tauri.conf.json` 的 `plugins.updater.pubkey`，并把 `plugins.updater.endpoints` 改成你自己的 `updater.json` 地址。
- 发布新版时用私钥构建，生成的 `.sig` 与 `updater.json` 一起放到你的站点对应路径下（仓库 `scripts/make-updater-manifest.mjs` 可生成更新清单）。
- 私钥丢失后无法再为已分发版本签更新，只能换新密钥并发新版让用户手动重装，请离线备份。

远程配置热更新同理：`security.configSigningPublicKeyHex` 填你自己的 Ed25519 公钥，签名私钥只存本机（`scripts/pack-remote-config.mjs` 通过环境变量 `APEXLINK_CONFIG_PRIVKEY_PEM` 读取私钥路径），不要把私钥写进任何配置文件或仓库。

---

## 安全说明

- **密钥只存本机**：用户的 API 密钥与登录令牌存放在 Windows 凭据管理器（DPAPI 保护），界面、日志与状态文件不出现明文密钥；代码中不含任何管理员密钥或上游渠道信息。
- **配置写前备份**：每次写入各工具配置前，先把原文件备份到本机数据目录（`%APPDATA%\ApexLinkHelper\backups\`），写入为合并模式、保留原有其它配置项，可一键还原。备份文件与当时配置一致（可能含密钥），仅存放在用户本机。
- 网络请求只发往品牌配置里填写的控制台与接口域名，由 Rust 侧统一发出。
- 发布前建议跑一遍仓库自带的密钥扫描：`node scripts/scan-secrets.mjs`（加 `--strict` 时有疑似真实命中会以非零码退出，可挂 CI）。扫描只报文件与行号，命中值一律打码。

---

## 许可证

本项目采用 [MIT 许可证](LICENSE)，版权归 ApexLink / 极衡科技（2026）。

**允许商用**：可以自由使用、复制、修改、合并、发布、分发、再授权乃至销售本软件的副本，包括拿去做你自己中转站的白标客户端。唯一条件：**在软件的所有副本或重要部分中，必须保留版权声明与 MIT 许可证声明**（即保留 `LICENSE` 文件内容或等效声明）。

软件按「现状」提供，不附带任何明示或默示担保；因使用本软件产生的索赔、损害或其他责任，作者与版权人不承担责任。完整条款见 [LICENSE](LICENSE)。
