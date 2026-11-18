/**
 * antdv 4 的 DatePicker / TimePicker 底层用 dayjs，语言**不走** ConfigProvider 的 locale ——
 * 只配 zh_CN 会让星期、月份、占位符、今天/确定按钮仍然是英文。
 * 任何独立窗口只要用了 antd 的日期时间组件，就要在入口 import 本模块一次。
 */
import 'dayjs/locale/zh-cn'
import dayjs from 'dayjs'

dayjs.locale('zh-cn')

export default dayjs
