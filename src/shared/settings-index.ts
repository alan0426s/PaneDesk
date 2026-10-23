/**
 * 设置全文搜索索引。
 *
 * 为什么是静态索引：设置项分散在 4 个页面组件里，且页面用 KeepAlive 缓存、
 * 未访问过就还没挂载 —— 想在搜索时拿到「所有行」只能靠一份声明式清单。
 * 每条的 section 必须与 SettingsSection 的 title 完全一致，因为跳转锚点是
 * `#sec-${section}`（SettingsSection 的 id 规则）。
 *
 * 新增设置行时：同步在这里补一条，并顺手加 keywords（中英同义词，提升命中率）。
 */
export interface SettingEntry {
  /** 左侧导航 key（App.vue navItems） */
  page: string
  pageLabel: string
  /** SettingsSection title（必须精确一致） */
  section: string
  title: string
  subtitle?: string
  /** 同义词：英文名、口语说法、旧名 */
  keywords?: string[]
}

export const SETTINGS_INDEX: SettingEntry[] = [
  // ---------------- 设置 · 外观 ----------------
  {
    page: 'settings',
    pageLabel: '设置',
    section: '外观',
    title: '主题',
    subtitle: '暗色 / 亮色，设置窗与所有桌面挂件共用',
    keywords: ['theme', 'dark', 'light', '暗色', '亮色', '深色', '浅色', '配色', '外观'],
  },
  {
    page: 'settings',
    pageLabel: '通用',
    section: '外观',
    title: '任务栏透明',
    subtitle: '让 Windows 任务栏变透明（仅 Win11，实时生效无需重启）',
    keywords: ['taskbar', 'transparent', '任务栏', '透明', '底栏', 'windows'],
  },
  {
    page: 'settings',
    pageLabel: '通用',
    section: '外观',
    title: '任务栏不透明度',
    subtitle: '0% 完全透明，100% 接近系统默认',
    keywords: ['taskbar', 'opacity', '任务栏', '不透明', '透明度', '滑杆'],
  },
  // ---------------- 设置 · 系统 ----------------
  {
    page: 'settings',
    pageLabel: '设置',
    section: '系统',
    title: '开机自启动',
    subtitle: '登录 Windows 后自动运行',
    keywords: ['autostart', 'startup', 'run', '开机', '启动', '登录', '自启'],
  },
  {
    page: 'settings',
    pageLabel: '设置',
    section: '系统',
    title: '显示桌面图标',
    subtitle: '隐藏 Explorer 桌面图标，桌面更干净',
    keywords: ['desktop icons', 'icons', '桌面图标', '隐藏图标', 'explorer'],
  },
  {
    page: 'settings',
    pageLabel: '设置',
    section: '系统',
    title: '桌面图标快捷键',
    subtitle: '全局快捷键，一键隐藏 / 显示桌面图标',
    keywords: ['shortcut', 'hotkey', 'desktop icons', '快捷键', '热键', '桌面图标', '隐藏', '显示', '图标'],
  },
  // ---------------- 设置 · 配置备份 ----------------
  {
    page: 'settings',
    pageLabel: '设置',
    section: '配置备份',
    title: '导出配置',
    subtitle: '打包 Dock / 整理 / 随记 / 时钟 / 监控设置',
    keywords: ['export', 'backup', 'save', '导出', '备份', '保存', '配置文件'],
  },
  {
    page: 'settings',
    pageLabel: '设置',
    section: '配置备份',
    title: '导入配置',
    subtitle: '从备份文件恢复全部设置',
    keywords: ['import', 'restore', '导入', '恢复', '备份', '还原'],
  },
  // ---------------- 设置 · 桌面时钟 ----------------
  {
    page: 'settings',
    pageLabel: '设置',
    section: '桌面时钟',
    title: '显示桌面时钟',
    subtitle: '桌面时钟挂件开关',
    keywords: ['clock', 'time', '时钟', '时间', '挂件', '显示'],
  },
  {
    page: 'settings',
    pageLabel: '设置',
    section: '桌面时钟',
    title: '时间字号',
    subtitle: '整块挂件按此字号等比缩放',
    keywords: ['clock size', 'font', '字号', '大小', '缩放', '时钟'],
  },
  {
    page: 'settings',
    pageLabel: '设置',
    section: '桌面时钟',
    title: '显示秒',
    subtitle: '时间右侧的小字秒数',
    keywords: ['seconds', '秒', '秒针', '时钟'],
  },
  {
    page: 'settings',
    pageLabel: '设置',
    section: '桌面时钟',
    title: '显示天气',
    subtitle: '城市 / 天气 / 温度 / 高低温 / 风向 / 湿度',
    keywords: ['weather', '天气', '温度', '湿度', '风向', '城市'],
  },
  {
    page: 'settings',
    pageLabel: '设置',
    section: '桌面时钟',
    title: '天气城市',
    subtitle: '输入城市名筛选，点选结果生效',
    keywords: ['city', 'weather', '城市', '天气', '地区'],
  },
  // ---------------- 设置 · 系统监控 ----------------
  {
    page: 'settings',
    pageLabel: '设置',
    section: '系统监控',
    title: '显示系统监控',
    subtitle: 'CPU / 内存 / 磁盘 / 网速挂件开关',
    keywords: ['sysmon', 'monitor', '监控', '挂件', '显示'],
  },
  {
    page: 'settings',
    pageLabel: '设置',
    section: '系统监控',
    title: '收起方式',
    subtitle: '收起到屏幕顶部之外，鼠标碰到才滑下来',
    keywords: ['collapse', 'hide', '收起', '隐藏', '滑出', '自动隐藏'],
  },
  {
    page: 'settings',
    pageLabel: '设置',
    section: '系统监控',
    title: '字号',
    subtitle: '监控挂件按此字号缩放',
    keywords: ['font', 'size', '字号', '大小', '缩放', '监控'],
  },
  {
    page: 'settings',
    pageLabel: '设置',
    section: '系统监控',
    title: '显示项',
    subtitle: 'CPU / 内存 / 磁盘 / 网速 / GPU 勾选',
    keywords: ['cpu', 'gpu', 'memory', 'disk', 'network', '内存', '磁盘', '网速', '显存'],
  },
  // ---------------- 设置 · 关于 ----------------
  {
    page: 'settings',
    pageLabel: '设置',
    section: '关于',
    title: 'PaneDesk',
    subtitle: 'Tauri 2 + Vue 3 · 桌面 Dock 与桌面整理',
    keywords: ['about', 'version', '版本', '关于', 'panedesk'],
  },

  // ---------------- 下载中心 ----------------
  {
    page: 'download',
    pageLabel: '下载中心',
    section: '一键下载',
    title: 'Filee',
    subtitle: '开源离线文件转换器，拖放即转 255 种格式',
    keywords: ['filee', '文件转换', '格式转换', '转换器', 'pdf', '图片转换', '离线', '开源'],
  },
  {
    page: 'download',
    pageLabel: '下载中心',
    section: '一键下载',
    title: 'LocalSend',
    subtitle: '局域网跨设备传文件，开源免费',
    keywords: ['localsend', '传文件', '局域网', 'airdrop', '投送', '跨设备'],
  },
  {
    page: 'download',
    pageLabel: '下载中心',
    section: '一键下载',
    title: 'Honeyview',
    subtitle: '轻量看图，压缩包内直接翻图',
    keywords: ['honeyview', '看图', '图片', '压缩包', 'raw', 'bandizip'],
  },
  {
    page: 'download',
    pageLabel: '下载中心',
    section: '一键下载',
    title: 'Mocreak',
    subtitle: 'Office 部署：一键安装 / 卸载 / 修复',
    keywords: ['mocreak', 'office', '部署', '安装 office', 'odt'],
  },
  {
    page: 'download',
    pageLabel: '下载中心',
    section: '一键下载',
    title: 'Actus Clicker',
    subtitle: '鼠标连点器 / 自动化点击',
    keywords: ['actus', 'clicker', '连点器', '点击器', '宏', '自动化'],
  },
  {
    page: 'download',
    pageLabel: '下载中心',
    section: '一键下载',
    title: 'Steam',
    subtitle: 'PC 游戏平台',
    keywords: ['steam', '游戏', 'store', '客户端'],
  },
  {
    page: 'download',
    pageLabel: '下载中心',
    section: '一键下载',
    title: 'WeGame',
    subtitle: '腾讯游戏平台',
    keywords: ['wegame', '腾讯', '游戏', 'lol', '英雄联盟'],
  },
  {
    page: 'download',
    pageLabel: '下载中心',
    section: '一键下载',
    title: 'Microsoft Edge',
    subtitle: '微软 Chromium 浏览器',
    keywords: ['edge', '浏览器', '微软', 'browser'],
  },
  {
    page: 'download',
    pageLabel: '下载中心',
    section: '一键下载',
    title: 'Google Chrome',
    subtitle: 'Google 浏览器',
    keywords: ['chrome', '谷歌', '浏览器', 'browser', 'google'],
  },
  {
    page: 'download',
    pageLabel: '下载中心',
    section: '一键下载',
    title: 'Geek Uninstaller',
    subtitle: '强力卸载并清理残留，免安装',
    keywords: ['geek', 'uninstaller', '卸载', '卸载工具', '强力卸载', '残留', '清理'],
  },
  {
    page: 'download',
    pageLabel: '下载中心',
    section: '一键下载',
    title: 'Bandizip',
    subtitle: '轻量压缩 / 解压，支持 ZIP / 7Z / RAR',
    keywords: ['bandizip', 'bandisoft', '压缩', '解压', 'zip', '7z', 'rar', '压缩包'],
  },
  // ---------------- 工具箱 ----------------
  {
    page: 'toolbox',
    pageLabel: '工具箱',
    section: '图片压缩',
    title: '图片压缩',
    subtitle: '批量压缩 JPG / PNG / WebP，可调质量',
    keywords: ['图片压缩', '压缩图片', 'caesium', 'jpg', 'jpeg', 'png', 'webp', '体积'],
  },
  {
    page: 'toolbox',
    pageLabel: '工具箱',
    section: '视频下载',
    title: '视频下载',
    subtitle: '直链 / yt-dlp 站点解析，独立窗口使用',
    keywords: ['视频下载', '下载视频', 'yt-dlp', 'bilibili', 'youtube', '媒体', '视频'],
  },
  {
    page: 'toolbox',
    pageLabel: '工具箱',
    section: '二维码工具',
    title: '生成二维码',
    subtitle: '链接 / 文本 → 二维码，支持配色、圆点、码眼与 logo',
    keywords: ['qr', 'qrcode', '二维码', '生成', '链接', '美化', '渐变', 'logo'],
  },
  {
    page: 'toolbox',
    pageLabel: '工具箱',
    section: '二维码工具',
    title: '识别二维码',
    subtitle: '二维码图片 → 链接 / 文本，可选图、Ctrl+V 或拖入',
    keywords: ['qr', 'scan', '二维码', '识别', '解析', '解码', '扫一扫', '图片'],
  },
  {
    page: 'toolbox',
    pageLabel: '工具箱',
    section: '二维码工具',
    title: '二维码美化',
    subtitle: '点样式 / 码眼 / 渐变 / 透明底 / 中心 logo',
    keywords: ['qr', 'style', '美化', '颜色', '渐变', '圆角', '透明', 'logo', '纠错'],
  },
  {
    page: 'download',
    pageLabel: '下载中心',
    section: '下载位置',
    title: '保存目录',
    subtitle: '安装包存放路径，可一键打开',
    keywords: ['download', '下载目录', '保存位置', '文件夹', '路径'],
  },

  // ---------------- Dock 设置 ----------------
  {
    page: 'dock',
    pageLabel: 'Dock 设置',
    section: '外观',
    title: '图标大小',
    subtitle: 'Dock 图标的基准边长',
    keywords: ['icon size', 'size', '图标', '大小', 'dock'],
  },
  {
    page: 'dock',
    pageLabel: 'Dock 设置',
    section: '外观',
    title: '放大峰值',
    subtitle: '鼠标划过时图标的放大倍数上限',
    keywords: ['peak', 'zoom', 'magnify', '放大', '缩放', '峰值', 'dock'],
  },
  {
    page: 'dock',
    pageLabel: 'Dock 设置',
    section: '外观',
    title: '图标间距',
    subtitle: '相邻图标之间的空隙',
    keywords: ['spacing', 'gap', '间距', '空隙', 'dock'],
  },
  {
    page: 'dock',
    pageLabel: 'Dock 设置',
    section: '外观',
    title: '玻璃透明度',
    subtitle: '越高越透，0 为纯白实心',
    keywords: ['glass', 'transparency', '模糊', '磨砂', '透明', '透明度', '玻璃', '毛玻璃'],
  },
  {
    page: 'dock',
    pageLabel: 'Dock 设置',
    section: '磁贴',
    title: '磁贴列表',
    subtitle: '按住拖动换位置，顺序即 Dock 显示顺序',
    keywords: ['tile', 'tiles', '磁贴', '排序', '拖拽', '删除'],
  },
  {
    page: 'dock',
    pageLabel: 'Dock 设置',
    section: '添加磁贴',
    title: '添加磁贴',
    subtitle: '拖入文件 / 文件夹 / 应用，或手动填写路径与网站链接',
    keywords: ['add', 'tile', '添加', '拖入', '路径', '网站', 'url', 'exe', 'lnk'],
  },

  // ---------------- 桌面整理 ----------------
  {
    page: 'launcher',
    pageLabel: '桌面整理',
    section: '分类',
    title: '分类管理',
    subtitle: '新建 / 重命名 / 删除分类，拖动或用 ↑↓ 调顺序',
    keywords: ['group', 'category', '分类', '分组', '新建', '重命名', '删除', '排序'],
  },
  {
    page: 'launcher',
    pageLabel: '桌面整理',
    section: '磁贴',
    title: '磁贴列表',
    subtitle: '按分类分组，可拖动换位、切换所属分类',
    keywords: ['tile', 'tiles', '磁贴', '排序', '拖拽', '分类'],
  },
  {
    page: 'launcher',
    pageLabel: '桌面整理',
    section: '面板',
    title: '宽度',
    subtitle: '居中面板的宽度',
    keywords: ['width', 'panel', '宽度', '面板', '大小'],
  },
  {
    page: 'launcher',
    pageLabel: '桌面整理',
    section: '面板',
    title: '高度',
    subtitle: '居中面板的高度',
    keywords: ['height', 'panel', '高度', '面板', '大小'],
  },
  {
    page: 'launcher',
    pageLabel: '桌面整理',
    section: '面板',
    title: '玻璃透明度',
    subtitle: '面板玻璃越高越透',
    keywords: ['glass', 'transparency', '模糊', '磨砂', '透明', '透明度', '玻璃', '毛玻璃'],
  },
  {
    page: 'launcher',
    pageLabel: '桌面整理',
    section: '快捷键',
    title: '开关桌面整理',
    subtitle: '全局快捷键，呼出 / 收起居中面板',
    keywords: ['shortcut', 'hotkey', '快捷键', '热键', 'ctrl', 'alt', '全局'],
  },
  {
    page: 'launcher',
    pageLabel: '桌面整理',
    section: '添加磁贴',
    title: '添加磁贴',
    subtitle: '拖入文件 / 文件夹 / 应用，或手动填写',
    keywords: ['add', 'tile', '添加', '拖入', '路径', '网站', 'url'],
  },

  // ---------------- 桌面格子 ----------------
  {
    page: 'cells',
    pageLabel: '桌面格子',
    section: '桌面格子',
    title: '新增格子',
    subtitle: '新增一个整理格子（独立内容，拖文件进去即可）',
    keywords: ['widget', 'cell', '格子', '挂件', '新增', '添加', '桌面', '整理格子', '整理'],
  },
  {
    page: 'cells',
    pageLabel: '桌面格子',
    section: '桌面格子',
    title: '格子列表',
    subtitle: '查看已添加的格子、关闭 / 清空 / 删除',
    keywords: ['widget', 'cell', '格子', '列表', '删除', '关闭', '位置', '尺寸'],
  },
  {
    page: 'cells',
    pageLabel: '桌面格子',
    section: '整理格子外观',
    title: '圆角',
    subtitle: '全局：所有整理格子的圆角',
    keywords: ['radius', 'corner', '圆角', '直角', '格子', '外观'],
  },
  {
    page: 'cells',
    pageLabel: '桌面格子',
    section: '整理格子外观',
    title: '不透明度',
    subtitle: '全局：所有整理格子的玻璃不透明度',
    keywords: ['opacity', 'alpha', '透明', '不透明', '玻璃', '外观', '格子'],
  },
  {
    page: 'cells',
    pageLabel: '桌面格子',
    section: '整理格子外观',
    title: '模糊',
    subtitle: '全局：所有整理格子的背景模糊',
    keywords: ['blur', '模糊', '毛玻璃', '外观', '格子'],
  },

  // ---------------- 随记 ----------------
  {
    page: 'memo',
    pageLabel: '随记',
    section: '随记',
    title: '面板位置',
    subtitle: '常驻桌面 / 收起到屏幕顶部',
    keywords: ['position', 'panel', '位置', '常驻', '收起', '顶部', '随记'],
  },
  {
    page: 'memo',
    pageLabel: '随记',
    section: '随记',
    title: '玻璃不透明度',
    subtitle: '随记面板毛玻璃，越低越透',
    keywords: ['glass', 'opacity', '模糊', '磨砂', '透明', '不透明度', '毛玻璃'],
  },
  {
    page: 'memo',
    pageLabel: '随记',
    section: '随记',
    title: '随记条目',
    subtitle: '查看 / 删除已保存的随记',
    keywords: ['note', 'memo', '随记', '便签', '删除', '内容'],
  },
]
