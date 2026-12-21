<script setup lang="ts">
/**
 * 日月主题开关 · 借鉴 Lucian UX/UI Prompt #021 (Day–night sky switch)
 * 太阳旋钮滚过去、旋转变成带陨石坑的月亮；天空转深夜，云下沉消散，星星闪烁。
 * 紧凑胶囊版（56×28），用于设置工具栏与桌面整理头部。
 */
defineProps<{ dark: boolean; title?: string }>()
const emit = defineEmits<{ toggle: [] }>()

const STARS = [
  [8, 5, 3, 0], [15, 18, 2.5, -0.6], [24, 6, 3, -1.2],
  [12, 22, 2.5, -1.8], [32, 16, 2, -0.9], [5, 12, 2, -1.5],
]
</script>

<template>
  <button
    class="dns"
    :class="{ 'is-night': dark }"
    type="button"
    role="switch"
    :aria-checked="dark"
    :aria-label="title ?? (dark ? '切换到浅色' : '切换到深色')"
    :title="title ?? (dark ? '切换到浅色' : '切换到深色')"
    @click="emit('toggle')"
  >
    <span class="dns-sky" aria-hidden="true"></span>
    <span class="dns-halo" aria-hidden="true"><i></i><i></i><i></i></span>
    <span class="dns-stars" aria-hidden="true">
      <i
        v-for="(s, i) in STARS"
        :key="i"
        :style="{ left: s[0] + 'px', top: s[1] + 'px', width: s[2] + 'px', height: s[2] + 'px', animationDelay: s[3] + 's' } as any"
      />
    </span>
    <span class="dns-clouds" aria-hidden="true"><i></i><i></i></span>
    <span class="dns-knob" aria-hidden="true">
      <span class="dns-moon"><i></i><i></i><i></i></span>
    </span>
  </button>
</template>

<style scoped>
.dns {
  position: relative;
  width: 56px;
  height: 28px;
  flex: none;
  border: 0;
  padding: 0;
  border-radius: 999px;
  overflow: hidden;
  isolation: isolate;
  cursor: pointer;
  background: linear-gradient(180deg, #5DB7FF, #9ED8FF);
  box-shadow:
    inset 0 2px 5px rgba(0, 30, 80, .28),
    inset 0 -1px 2px rgba(255, 255, 255, .4),
    0 6px 14px -6px rgba(40, 110, 200, .7);
  transition: box-shadow .8s cubic-bezier(.22, 1, .36, 1);
  vertical-align: middle;
}
.dns:focus-visible { outline: 2px solid var(--dlg-accent, #0A84FF); outline-offset: 3px; }
.dns-sky {
  position: absolute;
  inset: 0;
  z-index: 0;
  background: linear-gradient(180deg, #141A3A, #232C5C);
  opacity: 0;
  transition: opacity .8s cubic-bezier(.22, 1, .36, 1);
}
.dns.is-night .dns-sky { opacity: 1; }
.dns.is-night {
  box-shadow:
    inset 0 2px 5px rgba(0, 0, 0, .5),
    inset 0 -1px 2px rgba(255, 255, 255, .08),
    0 6px 14px -6px rgba(20, 24, 70, .9);
}

.dns-halo {
  position: absolute;
  z-index: 1;
  left: 14px;
  top: 14px;
  width: 0;
  height: 0;
  transition: transform .9s cubic-bezier(.34, 1.56, .64, 1);
}
.dns-halo i {
  position: absolute;
  border-radius: 50%;
  background: rgba(255, 255, 255, .12);
}
.dns-halo i:nth-child(1) { width: 34px; height: 34px; margin: -17px; }
.dns-halo i:nth-child(2) { width: 46px; height: 46px; margin: -23px; }
.dns-halo i:nth-child(3) { width: 58px; height: 58px; margin: -29px; }
.dns.is-night .dns-halo { transform: translateX(28px); }

.dns-knob {
  position: absolute;
  z-index: 3;
  left: 3px;
  top: 3px;
  width: 22px;
  height: 22px;
  border-radius: 50%;
  overflow: hidden;
  background: radial-gradient(circle at 35% 30%, #FFF1A8, #FFD23F 45%, #F8A91E);
  box-shadow:
    0 3px 7px -2px rgba(140, 80, 0, .5),
    inset -2px -3px 5px rgba(200, 110, 0, .35),
    inset 2px 2px 4px rgba(255, 255, 255, .5);
  transition: transform .9s cubic-bezier(.34, 1.56, .64, 1);
}
.dns-moon {
  position: absolute;
  inset: 0;
  border-radius: 50%;
  background: radial-gradient(circle at 35% 30%, #F4F6FB, #C9CFDD 60%, #A9B0C2);
  opacity: 0;
  transform: translateX(100%);
  transition: transform .8s cubic-bezier(.22, 1, .36, 1), opacity .4s ease;
}
.dns-moon i {
  position: absolute;
  border-radius: 50%;
  background: #A3AABC;
  box-shadow: inset .5px 1px 1px rgba(0, 0, 0, .18);
}
.dns-moon i:nth-child(1) { left: 5px; top: 4px; width: 5px; height: 5px; }
.dns-moon i:nth-child(2) { left: 12px; top: 10px; width: 3.5px; height: 3.5px; }
.dns-moon i:nth-child(3) { left: 6px; top: 13px; width: 2.5px; height: 2.5px; }
.dns.is-night .dns-knob { transform: translateX(28px) rotate(200deg); }
.dns.is-night .dns-moon { opacity: 1; transform: none; }

.dns-clouds {
  position: absolute;
  z-index: 2;
  inset: 0;
  transition: transform .8s cubic-bezier(.22, 1, .36, 1), opacity .6s ease;
}
.dns-clouds i {
  position: absolute;
  border-radius: 999px;
  background: #fff;
}
.dns-clouds i:nth-child(1) {
  right: -4px;
  bottom: -6px;
  width: 30px;
  height: 14px;
  box-shadow: -12px 2px 0 -1.5px #fff, -20px 4px 0 -2.5px #fff;
}
.dns-clouds i:nth-child(2) {
  right: 6px;
  bottom: -9px;
  width: 24px;
  height: 13px;
  background: #E3F1FF;
  box-shadow: -11px 1px 0 -2px #E3F1FF;
  z-index: -1;
}
.dns.is-night .dns-clouds { transform: translateY(28px); opacity: 0; }

.dns-stars {
  position: absolute;
  z-index: 1;
  inset: 0;
  opacity: 0;
  transform: translateY(-8px);
  transition: transform .8s cubic-bezier(.22, 1, .36, 1), opacity .6s ease;
}
.dns-stars i {
  position: absolute;
  border-radius: 50%;
  background: #fff;
  box-shadow: 0 0 3px #fff;
  animation: dns-tw 2.4s ease-in-out infinite;
}
.dns.is-night .dns-stars { opacity: 1; transform: none; }
@keyframes dns-tw {
  50% { opacity: .3; transform: scale(.6); }
}

@media (prefers-reduced-motion: reduce) {
  .dns *, .dns { transition-duration: .01ms !important; animation: none !important; }
}
</style>
