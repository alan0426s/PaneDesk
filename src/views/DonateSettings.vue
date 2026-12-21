<script setup lang="ts">
/**
 * 设置 · 应用打赏：支付宝 / 微信收款码。
 * 点击二维码放大查看，右键（或长按）保存图片。
 */
import { Image as AImage } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import alipayUrl from '@/assets/donate-alipay.jpg'
import wechatUrl from '@/assets/donate-wechat.png'

interface Code {
  key: string
  name: string
  hint: string
  url: string
  accent: string
  badge: string
}

const codes: Code[] = [
  {
    key: 'alipay',
    name: '支付宝',
    hint: '打开支付宝 → 扫一扫',
    url: alipayUrl,
    accent: '#1677ff',
    badge: '支',
  },
  {
    key: 'wechat',
    name: '微信',
    hint: '打开微信 → 扫一扫',
    url: wechatUrl,
    accent: '#07c160',
    badge: '微',
  },
]

/** 下载二维码到本地 */
function saveImage(code: Code) {
  const a = document.createElement('a')
  a.href = code.url
  a.download = `PaneDesk-打赏-${code.name}.${code.key === 'wechat' ? 'png' : 'jpg'}`
  document.body.appendChild(a)
  a.click()
  a.remove()
}

</script>

<template>
  <SettingsSection
    title="应用打赏"
    desc="如果 PaneDesk 帮到了你，可以扫码请作者喝杯咖啡。你的支持是持续更新的动力。"
    anchor="应用打赏"
    icon="sparkle"
  >
    <div class="donate-intro">
      <span class="donate-heart">♥</span>
      <span>感谢每一份鼓励，我会继续把细节做好。</span>
    </div>

    <div class="donate-grid">
      <div v-for="code in codes" :key="code.key" class="donate-card" :style="{ '--code-accent': code.accent }">
        <div class="donate-card-head">
          <span class="donate-badge">{{ code.badge }}</span>
          <div class="donate-title">
            <b>{{ code.name }}</b>
            <small>{{ code.hint }}</small>
          </div>
        </div>

        <div class="donate-qr-wrap">
          <AImage
            :src="code.url"
            class="donate-qr"
            :alt="`${code.name}收款码`"
          />
          <div class="donate-qr-tip">点击放大 · 可用下方按钮保存</div>
        </div>

        <button type="button" class="donate-save" @click="saveImage(code)">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
            <path d="M12 3v12M8 11l4 4 4-4M5 19h14" />
          </svg>
          保存二维码
        </button>
      </div>
    </div>

    <p class="donate-foot">金额随意，量力而行。截图或记账都不必要，开心就好 ☺</p>
  </SettingsSection>
</template>

<style scoped>
.donate-intro {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 12px 16px;
  margin-bottom: 18px;
  border-radius: 12px;
  background: rgba(220, 105, 140, .08);
  border: 1px solid rgba(220, 105, 140, .16);
  font-size: 12.5px;
  color: var(--fg-2);
}
.donate-heart {
  font-size: 15px;
  color: #e0608c;
  line-height: 1;
}

.donate-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 16px;
  max-width: 620px;
}
@media (max-width: 640px) {
  .donate-grid { grid-template-columns: 1fr; }
}

.donate-card {
  display: flex;
  flex-direction: column;
  align-items: center;
  padding: 18px 16px 16px;
  border-radius: 16px;
  background: var(--card-bg, rgba(128, 128, 128, .05));
  border: 1px solid var(--card-border, rgba(128, 128, 128, .16));
  transition: transform .2s, box-shadow .2s, border-color .2s;
}
.donate-card:hover {
  transform: translateY(-3px);
  border-color: var(--code-accent);
  box-shadow: 0 16px 34px -22px var(--code-accent);
}

.donate-card-head {
  display: flex;
  align-items: center;
  gap: 10px;
  align-self: stretch;
  margin-bottom: 14px;
}
.donate-badge {
  width: 34px;
  height: 34px;
  flex: none;
  display: grid;
  place-items: center;
  border-radius: 10px;
  background: var(--code-accent);
  color: #fff;
  font-size: 15px;
  font-weight: 700;
}
.donate-title { display: flex; flex-direction: column; line-height: 1.35; }
.donate-title b { font-size: 14px; color: var(--fg); }
.donate-title small { font-size: 11px; color: var(--fg-3); }

.donate-qr-wrap {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  padding: 12px;
  border-radius: 12px;
  background: #fff;
  box-shadow: inset 0 0 0 1px rgba(0, 0, 0, .04);
}
.donate-qr {
  width: 190px;
  height: 190px;
  display: block;
  object-fit: contain;
  background: #fff;
}
.donate-qr-tip {
  font-size: 10.5px;
  color: #999;
}

.donate-save {
  margin-top: 14px;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 7px 14px;
  border-radius: 9px;
  border: 1px solid var(--code-accent);
  background: transparent;
  color: var(--code-accent);
  font-size: 12px;
  cursor: pointer;
  transition: background .18s, color .18s;
}
.donate-save:hover { background: var(--code-accent); color: #fff; }
.donate-save svg { width: 14px; height: 14px; }

.donate-foot {
  margin: 20px 0 2px;
  font-size: 11.5px;
  color: var(--fg-3);
}
</style>
