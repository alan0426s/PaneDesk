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
import actusLogo from '@/assets/toolbox/actus.png'
import argusLogo from '@/assets/toolbox/argus.svg'
import bandizipLogo from '@/assets/toolbox/bandizip.svg'
import chromeLogo from '@/assets/toolbox/chrome.svg'
import edgeLogo from '@/assets/toolbox/edge.svg'
import fileeLogo from '@/assets/toolbox/filee.svg'
import geekLogo from '@/assets/toolbox/geek.png'
import honeyviewLogo from '@/assets/toolbox/honeyview.png'
import localsendLogo from '@/assets/toolbox/localsend.png'
import mocreakLogo from '@/assets/toolbox/mocreak.png'
import steamLogo from '@/assets/toolbox/steam.png'
import wegameLogo from '@/assets/toolbox/wegame.svg'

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
  /** 官网 logo，打包进应用（不依赖联网 / 第三方图床） */
  logo: string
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
  /**
   * 分组：不填 = 「一键下载」（通用工具）；
   * `linked` = 「联动下载」——这些软件会和 PaneDesk 自己的功能对接，
   * 装好后对应入口（例如开始菜单的任务管理器）会直接指向它。
   */
  group?: 'linked'
  /**
   * 存放位置：不填 = `<下载>\PaneDesk`（安装包，装完就能删）；
   * `apps` = `%LOCALAPPDATA%\PaneDesk\apps`——便携版/长期留着用的工具，
   * 不会被「清空下载文件夹」或系统存储感知扫走。
   */
  dest?: 'apps'
}

/**
 * 联动下载：装完之后 PaneDesk 的某个入口会用它。
 * 目前只有 Argus（开始菜单里的「任务管理器」格子 + 任务管理器快捷键）。
 *
 * 这里刻意给**免安装版**（单文件 exe）：不用管理员、不写注册表，
 * 存到 `%LOCALAPPDATA%\PaneDesk\apps` 长期保留 —— 用户清空下载文件夹也不受影响。
 */
export const LINKED_TOOLS: Tool[] = [
  {
    id: 'argus',
    name: 'Argus',
    logo: argusLogo,
    group: 'linked',
    dest: 'apps',
    meta: 'Windows 10/11 x64 · 免安装单文件 · 约 26 MB · 开源 AGPL-3.0',
    desc: '用 Rust 直接读 Windows 原生接口的现代任务管理器，GPU 绘制。进程树、每进程磁盘读写、端口占用、文件占用、启动项与服务、最近 7 天历史都在一个窗口里，还能接管 Ctrl+Shift+Esc。',
    homepage: 'https://argustask.com/download/',
    url: 'https://dl.argustask.com/v0.5.0/Argus_0.5.0_x64.exe',
    file: 'Argus_x64.exe',
    resolve: {
      kind: 'github',
      repo: 'Ray-lea/Argus',
      // 免安装版资产名以 `_x64.exe` 结尾，安装版是 `_x64-setup.exe`
      contains: ['_x64.exe'],
      excludes: ['setup'],
    },
    note: '免安装版：下载到应用数据目录（%LOCALAPPDATA%\\com.desk.app\\apps），清空下载文件夹也不会被删；开始菜单的「任务管理器」会直接打开它，快捷键可在这张卡片里设置',
  },
]

export const TOOLS: Tool[] = [
  {
    id: 'filee',
    name: 'Filee',
    logo: fileeLogo,
    meta: 'Windows · 约 128 MB · 开源免费',
    desc: '开源离线文件转换器：把文件拖到光标处的格式圆环上，就能转成 PDF、图片、文档等 255 种格式；全程在本机完成，不上传服务器，Windows / macOS / Linux 通用。',
    homepage: 'https://filee.sh/zh-cn/',
    url: 'https://github.com/KnifeLemon/Filee/releases/download/v2.0.0/Filee-2.0.0-win-Setup.exe',
    file: 'Filee-Setup.exe',
    resolve: {
      kind: 'github',
      repo: 'KnifeLemon/Filee',
      contains: ['win-Setup.exe'],
      excludes: ['Portable'],
    },
    note: 'GitHub 直连失败时会自动走加速镜像',
  },
  {
    id: 'localsend',
    name: 'LocalSend',
    logo: localsendLogo,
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
    logo: honeyviewLogo,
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
    logo: mocreakLogo,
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
    logo: actusLogo,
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
    logo: steamLogo,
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
    logo: wegameLogo,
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
    logo: edgeLogo,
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
    logo: chromeLogo,
    meta: 'Windows · 约 13 MB · 在线安装',
    desc: 'Google 的浏览器，扩展生态最全，书签 / 密码 / 历史跨设备同步，开发者工具一直是同类里最好用的那一档。',
    homepage: 'https://support.google.cn/chrome/answer/95346?hl=zh-Hans',
    url: 'https://dl.google.com/chrome/install/latest/chrome_installer.exe',
    file: 'ChromeSetup.exe',
    note: '官方在线安装器；国内访问 Google 更新服务可能较慢',
  },
  {
    id: 'geek',
    name: 'Geek Uninstaller',
    logo: geekLogo,
    meta: 'Windows · 约 5 MB · 免费',
    desc: '轻量卸载工具：列表里选一个程序就能卸载，完事后扫描注册表和安装目录残留；遇到卸载报错、装了一半的软件还能强制移除，免安装、单文件运行。',
    homepage: 'https://geekuninstaller.com/download',
    url: 'https://geekuninstaller.com/geek.zip',
    file: 'geek.zip',
    note: '官方免安装压缩包，解压后直接运行 geek.exe',
  },
  {
    id: 'bandizip',
    name: 'Bandizip',
    logo: bandizipLogo,
    meta: 'Windows · 约 7 MB · 免费',
    desc: '轻量压缩 / 解压工具：支持 ZIP、7Z、RAR、ALZ、EGG 等常见格式，右键菜单集成，不展开就能预览和编辑压缩包里的文件，日常使用免费版就够。',
    homepage: 'https://www.bandisoft.com/bandizip/',
    url: 'https://www.bandisoft.com/bandizip/dl.php?web',
    file: 'Bandizip-Setup.exe',
    note: '官方在线安装器，会自动跳转到当前最新的 x64 版本',
  },
]
