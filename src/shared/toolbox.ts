/**
 * 工具箱目录。
 *
 * 一个工具 = 一份「介绍 + 官网 + 去哪儿拿最新安装包」的声明。链接分两层：
 * - `url`：写死的兜底直链（解析失败/断网时仍然能点）；
 * - `resolve`：真正的来源。点下载时先按规则去官网现场解析最新版直链：
 *   - `page`：抓下载页 HTML，扫 `prefix … suffix` 之间的链接（Actus / Mocreak）；
 *   - `github`：查 GitHub Releases 最新资产（LocalSend）。
 *
 * 新增工具：在这里加一条，然后在 `settings-index.ts` 补搜索索引即可，后端无需改动。
 */
export interface ToolResolvePage {
  kind: 'page'
  /** 官方下载页（不是首页） */
  page: string
  /** 正则：在页面 HTML 里找直链。带捕获组时可以配合 template 拼地址 */
  pattern: string
  /**
   * 可选：把捕获组拼回完整直链。`$1` 是第 1 个捕获组。
   * 有些站点的直链由「版本号 + 文件名」两个字段组成（Actus），匹配不到整串 URL。
   */
  template?: string
  /** 命中但要跳过的关键词（如 Portable） */
  excludes?: string[]
}
export interface ToolResolveGithub {
  kind: 'github'
  /** owner/repo */
  repo: string
  /** 资产名必须同时包含这些子串，大小写敏感（GitHub 资产名就是这个名字） */
  contains: string[]
  excludes?: string[]
}
export interface Tool {
  id: string
  name: string
  icon: string
  /** 副标题：平台 + 体积 */
  meta: string
  desc: string
  homepage: string
  /** 兜底直链 */
  url: string
  /** 兜底文件名（URL 末段不可用/无扩展名时用） */
  file: string
  resolve?: ToolResolvePage | ToolResolveGithub
  /** 下载按钮下的补充说明（在线安装器之类） */
  note?: string
}

export const TOOLS: Tool[] = [
  {
    id: 'localsend',
    name: 'LocalSend',
    icon: '📡',
    meta: 'Windows · 约 60 MB · 开源免费',
    desc: '局域网跨设备传文件：手机、平板、电脑连同一个 Wi-Fi 就能互传，不经过服务器、不限速、不用注册账号，Windows / macOS / Linux / Android / iOS 全平台互通。',
    homepage: 'https://localsend.org/zh-CN',
    url: 'https://github.com/localsend/localsend/releases/download/v1.18.2/LocalSend-1.18.2-windows-x86-64.exe',
    file: 'LocalSend-windows-x86-64.exe',
    resolve: {
      kind: 'github',
      repo: 'localsend/localsend',
      contains: ['windows-x86-64', '.exe'],
      excludes: ['unsigned', 'CLI'],
    },
    note: 'GitHub 直连失败时会自动走加速镜像',
  },
  {
    id: 'honeyview',
    name: 'Honeyview',
    icon: '🖼️',
    meta: 'Windows · 约 8 MB · 免费',
    desc: '轻量看图工具，启动快、占用小。不用解压就能在压缩包里翻图，支持 RAW、PSD、HDR，漫画模式可以一次连读多张。',
    homepage: 'https://www.bandisoft.com/honeyview/',
    url: 'https://www.bandisoft.com/honeyview/dl.php',
    file: 'HONEYVIEW-SETUP.EXE',
    note: '链接会跳转到官方当前最新版',
  },
  {
    id: 'mocreak',
    name: 'Mocreak',
    icon: '📄',
    meta: 'Windows · 约 28 MB · 开源',
    desc: '开源的 Microsoft Office 部署工具：图形界面勾选 Word / Excel / PowerPoint 等组件，一键安装、卸载、修复，不用再背 ODT 命令行。',
    homepage: 'https://www.mocreak.com/',
    url: 'https://gitee.com/OdysseusYuan/Mocreak/releases/download/v2.4.1/Mocreak_Installer_v2.4.1.407.exe',
    file: 'Mocreak_Setup.exe',
    resolve: {
      kind: 'page',
      page: 'https://www.mocreak.com/download.html',
      pattern: String.raw`https://gitee\.com/OdysseusYuan/Mocreak/releases/download/[^"\\]+/Mocreak_Installer[^"\\]*\.exe`,
    },
  },
  {
    id: 'actus',
    name: 'Actus Clicker',
    icon: '🖱️',
    meta: 'Windows · 约 34 MB · 免费',
    desc: '鼠标连点器：屏幕取点、设定间隔与次数，支持宏与全局热键，挂机、批量确认这类重复点击可以交给它。',
    homepage: 'https://actusclicker.com/zh',
    url: 'https://download.actusclicker.com/v0.1.25/Actus-v0.1.25-windows-x86_64-setup.exe',
    file: 'Actus-setup.exe',
    resolve: {
      kind: 'page',
      page: 'https://actusclicker.com/zh/download',
      // 页面里只有 version + filename 两个字段，直链要自己拼
      pattern: String.raw`Actus-v([\d.]+)-windows-x86_64-setup\.exe`,
      template: 'https://download.actusclicker.com/v$1/Actus-v$1-windows-x86_64-setup.exe',
    },
  },
  {
    id: 'steam',
    name: 'Steam',
    icon: '🎮',
    meta: 'Windows · 约 2 MB · 在线安装',
    desc: '全球最大的 PC 游戏平台：买游戏、云存档、创意工坊、好友联机一站式，还有大量免费游戏与试玩版。',
    homepage: 'https://store.steampowered.com/about/',
    url: 'https://cdn.akamai.steamstatic.com/client/installer/SteamSetup.exe',
    file: 'SteamSetup.exe',
    note: '官方在线安装器，运行后自动下载完整客户端',
  },
  {
    id: 'wegame',
    name: 'WeGame',
    icon: '🕹️',
    meta: 'Windows · 约 7 MB · 在线安装',
    desc: '腾讯的游戏平台，《英雄联盟》《无畏契约》等国服游戏从这里启动，附带网络加速、截图录制和游戏社区。',
    homepage: 'https://www.wegame.com.cn/',
    url: 'https://dldir1.qq.com/tgc/wegame/miniloader/WeGameMiniLoader.std.7.06.27.1446.exe',
    file: 'WeGameSetup.exe',
    note: '官网当前的极速安装器，运行后在线拉取完整客户端',
  },
  {
    id: 'edge',
    name: 'Microsoft Edge',
    icon: '🌊',
    meta: 'Windows · 约 2 MB · 在线安装',
    desc: '微软的 Chromium 内核浏览器：垂直标签页、睡眠标签页省内存，内置翻译与 PDF 阅读，和 Windows、Office 账号打通。',
    homepage: 'https://explore.microsoft.com/zh-cn/edge/download?form=MA13FJ',
    url: 'https://go.microsoft.com/fwlink/?linkid=2108834&Channel=Stable&language=zh-CN&Consent=1',
    file: 'MicrosoftEdgeSetup.exe',
    note: '官方在线安装器（fwlink 直连微软）',
  },
  {
    id: 'chrome',
    name: 'Google Chrome',
    icon: '🌐',
    meta: 'Windows · 约 13 MB · 在线安装',
    desc: 'Google 的浏览器，扩展生态最全，书签 / 密码 / 历史跨设备同步，开发者工具一直是同类里最好用的那一档。',
    homepage: 'https://support.google.cn/chrome/answer/95346?hl=zh-Hans',
    url: 'https://dl.google.com/chrome/install/latest/chrome_installer.exe',
    file: 'ChromeSetup.exe',
    note: '官方在线安装器；国内访问 Google 更新服务可能较慢',
  },
]
