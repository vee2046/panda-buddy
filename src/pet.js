'use strict';

const invoke = window.__TAURI__.core.invoke;
const listen = window.__TAURI__.event.listen;

const POSES = ['sit', 'lie', 'belly'];
const DEFAULT_ASSETS = {
  sit: 'assets/panda-sit.png',
  lie: 'assets/panda-lie.png',
  belly: 'assets/panda-belly.png',
};
const ASSETS = { ...DEFAULT_ASSETS };

const PANDA_W = 246;
const PANDA_H = 252;
const BASE_WIDTH = 330;

// 每个姿态的主体在图里的顶部比例（量自素材透明像素边界），
// 气泡就贴在这个位置上方，避免短身材的姿态看起来"气泡飘走了"
const POSE_TOP = { sit: 0.365, lie: 0.316, belly: 0.434 };
// 菜单固定挂在熊猫身上同一个高度，切姿势时窗口不会因为菜单而忽高忽低
const MENU_ANCHOR = 232;

const stage = document.getElementById('stage');
const pet = document.getElementById('pet');
const panda = document.getElementById('panda');
const bubble = document.getElementById('bubble');
const paper = bubble.querySelector('.paper');
const lineEl = bubble.querySelector('.line');
const shapeSvg = bubble.querySelector('.shape');
const shapePath = bubble.querySelector('.shape-path');
const menu = document.getElementById('menu');
const toggleLabel = document.getElementById('toggleLabel');

let cfg = null;
let scale = 1;

let currentPose = 'sit';
let lastSize = { w: 0, h: 0 };
let drag = null;
let dragging = false;
let busy = false;

function poseTopPx() {
  const ratio = POSE_TOP[currentPose] != null ? POSE_TOP[currentPose] : 0.2;
  return (1 - ratio) * PANDA_W * scale + 16 * scale;
}

function applyAnchors() {
  const top = Math.round(poseTopPx());
  bubble.style.bottom = `${top}px`;
  menu.style.bottom = `${Math.round(MENU_ANCHOR * scale)}px`;
  // 睡觉的 z 跟着头顶走，换姿势时不会飘在半空
  stage.style.setProperty('--pose-top', `${top}px`);
}

// ---------- 尺寸 ----------

function applyScale(next) {
  scale = Math.min(1.8, Math.max(0.5, Number(next) || 1));
  document.documentElement.style.setProperty('--s', String(scale));
  requestAnimationFrame(requestResize);
}

function drawBubbleShape() {
  if (bubble.classList.contains('hidden')) return;
  const w = Math.round(paper.offsetWidth);
  const h = Math.round(paper.offsetHeight);
  if (w < 10 || h < 10) return;

  const stroke = 2.6 * scale;
  const pad = stroke / 2;
  const radius = Math.min(24 * scale, (h - 16 * scale) / 2 - pad, w / 2 - pad);
  const baseW = 26 * scale;
  const tailH = 18 * scale;

  const x0 = pad;
  const y0 = pad;
  const x1 = w - pad;
  const yb = h - tailH - pad;
  const tipY = h - pad;

  const offsetInStage = (el) => {
    let x = 0;
    let node = el;
    while (node && node !== stage) {
      x += node.offsetLeft;
      node = node.offsetParent;
    }
    return x;
  };
  const headX = offsetInStage(pet) + panda.offsetWidth / 2;
  const wanted = headX - offsetInStage(bubble);
  const tailX = Math.min(
    Math.max(wanted, x0 + radius + baseW + 6 * scale),
    x1 - radius - baseW - 6 * scale
  );

  const rBase = 4 * scale;
  const rTip = 8 * scale;
  const p1 = { x: tailX + baseW / 2, y: yb };
  const p2 = { x: tailX, y: tipY };
  const p3 = { x: tailX - baseW / 2, y: yb };
  const corner = (prev, cur, next, r) => {
    const len = (a, b) => Math.hypot(b.x - a.x, b.y - a.y);
    const e1 = len(cur, prev);
    const e2 = len(cur, next);
    const rr = Math.min(r, e1 * 0.4, e2 * 0.4);
    const s1 = { x: cur.x + ((prev.x - cur.x) / e1) * rr, y: cur.y + ((prev.y - cur.y) / e1) * rr };
    const s2 = { x: cur.x + ((next.x - cur.x) / e2) * rr, y: cur.y + ((next.y - cur.y) / e2) * rr };
    return `L ${s1.x.toFixed(2)} ${s1.y.toFixed(2)} Q ${cur.x.toFixed(2)} ${cur.y.toFixed(2)} ${s2.x.toFixed(2)} ${s2.y.toFixed(2)}`;
  };

  const d = [
    `M ${x0 + radius} ${y0}`,
    `H ${x1 - radius}`,
    `A ${radius} ${radius} 0 0 1 ${x1} ${y0 + radius}`,
    `V ${yb - radius}`,
    `A ${radius} ${radius} 0 0 1 ${x1 - radius} ${yb}`,
    `H ${p1.x + rBase}`,
    corner({ x: p1.x + 60, y: yb }, p1, p2, rBase),
    corner(p1, p2, p3, rTip),
    corner(p2, p3, { x: p3.x - 60, y: yb }, rBase),
    `H ${x0 + radius}`,
    `A ${radius} ${radius} 0 0 1 ${x0} ${yb - radius}`,
    `V ${y0 + radius}`,
    `A ${radius} ${radius} 0 0 1 ${x0 + radius} ${y0}`,
    'Z',
  ].join(' ');

  shapeSvg.setAttribute('viewBox', `0 0 ${w} ${h}`);
  shapePath.setAttribute('d', d);
  shapePath.setAttribute('stroke-width', String(stroke));
}

function requestResize() {
  applyAnchors();
  drawBubbleShape();
  const width = Math.round(BASE_WIDTH * scale);
  const bubbleH = bubble.classList.contains('hidden') ? 0 : bubble.offsetHeight;
  const height = Math.round(Math.max(PANDA_H * scale, poseTopPx() + bubbleH + 6 * scale));
  const menuH = menu.classList.contains('hidden') ? 0 : menu.offsetHeight;
  const menuNeed = menuH ? MENU_ANCHOR * scale + menuH + 8 * scale : 0;
  const finalH = Math.round(Math.max(height, menuNeed));
  refreshHitRects();
  if (width === lastSize.w && finalH === lastSize.h) return;
  lastSize = { w: width, h: finalH };
  invoke('resize_window', { w: width, h: finalH }).catch(() => {});
}

function relRect(el, padX, padY) {
  const r = el.getBoundingClientRect();
  const px = r.width * (padX || 0);
  const py = r.height * (padY || 0);
  return [r.left + px, r.top + py, r.width - px * 2, r.height - py * 2];
}

// 命中区域必须和实际布局一致，否则窗口会在错误的时刻忽略鼠标，
// 表现就是"点不动"。布局会因为气泡/菜单的出现而变化，所以这里持续校正，
// 只在真正变了的时候才发给 Rust。
let lastRects = '';
function sendHitRects() {
  const petRect = relRect(panda, 0.05, 0.04).map((n) => Math.round(n / 2) * 2);
  const bubbleRect = bubble.classList.contains('hidden')
    ? null
    : relRect(bubble, 0, 0).map((n) => Math.round(n));
  const menuVisible = !menu.classList.contains('hidden');
  const key = JSON.stringify([petRect, bubbleRect, menuVisible]);
  if (key === lastRects) return;
  lastRects = key;
  invoke('set_hit_rects', { pet: petRect, bubble: bubbleRect, menu: menuVisible }).catch(() => {});
}

function refreshHitRects() {
  requestAnimationFrame(() => requestAnimationFrame(sendHitRects));
}
setInterval(sendHitRects, 200);

// ---------- 姿态 ----------

function setPose(pose) {
  pet.classList.toggle('sleeping', pose === 'lie');
  if (pose === currentPose) {
    sendHitRects();
    return;
  }
  currentPose = pose;
  panda.classList.add('fading');
  setTimeout(() => {
    panda.src = ASSETS[pose] || ASSETS.sit;
    panda.classList.remove('fading');
    requestResize();
    sendHitRects();
  }, 140);
}

// ---------- 气泡 ----------

const measureCanvas = document.createElement('canvas');
const measureCtx = measureCanvas.getContext('2d');

function fitTextWidth(text) {
  const fontPx = 15.5 * scale;
  measureCtx.font = `500 ${fontPx}px "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", "Segoe UI", system-ui, sans-serif`;
  const natural = measureCtx.measureText(text).width + text.length * 0.2 + 6;
  const max = 292 * scale;
  if (natural <= max) {
    lineEl.style.whiteSpace = 'nowrap';
    lineEl.style.width = `${Math.max(76 * scale, Math.ceil(natural))}px`;
  } else {
    lineEl.style.whiteSpace = 'normal';
    lineEl.style.width = `${max}px`;
  }
}

function showBubble(text) {
  hideMenu();
  lineEl.textContent = text;
  fitTextWidth(text);
  bubble.classList.remove('hidden');
  bubble.classList.remove('pop');
  void bubble.offsetWidth;
  bubble.classList.add('pop');
  requestAnimationFrame(() => {
    requestResize();
    sendHitRects();
    invoke('show_pet').catch(() => {});
  });
  bubble.addEventListener('animationend', requestResize, { once: true });
}

function hideBubble() {
  if (bubble.classList.contains('hidden')) return;
  bubble.classList.add('hidden');
  bubble.classList.remove('pop');
  requestAnimationFrame(requestResize);
}

function localLine() {
  const lines = window.PB_LINES || ['抱抱，先歇一会儿。'];
  return lines[Math.floor(Math.random() * lines.length)];
}

function isQuietNow() {
  if (!cfg || !cfg.quietNight) return false;
  const h = new Date().getHours();
  return h >= 0 && h < 7;
}

async function requestBubble(force) {
  if (busy) return;
  if (!force && isQuietNow()) return;
  busy = true;
  try {
    let text = null;
    if (cfg && cfg.apiKey && cfg.apiKey.trim()) {
      try {
        text = await invoke('ai_line');
      } catch {
        text = null;
      }
    }
    showBubble((text && text.trim()) || localLine());
  } finally {
    busy = false;
  }
}

// ---------- 右键菜单 ----------

function showMenu() {
  hideBubble();
  menu.classList.remove('hidden');
  if (cfg) toggleLabel.textContent = cfg.enabled ? '暂停' : '继续';
  requestResize();
  refreshHitRects();
}

function hideMenu() {
  if (menu.classList.contains('hidden')) return;
  menu.classList.add('hidden');
  requestResize();
  refreshHitRects();
}

function cyclePose() {
  const next = POSES[(POSES.indexOf(currentPose) + 1) % POSES.length];
  setPose(next);
  if (cfg) {
    cfg.pose = next;
    invoke('save_config_cmd', { cfg }).catch(() => {});
  }
}

menu.addEventListener('click', async (e) => {
  const btn = e.target.closest('button');
  if (!btn) return;
  const act = btn.dataset.act;
  if (act === 'pose') {
    cyclePose();
    return;
  }
  hideMenu();
  if (act === 'bubble') requestBubble(true);
  else if (act === 'settings') invoke('open_settings').catch(() => {});
  else if (act === 'toggle') {
    if (!cfg) return;
    cfg.enabled = !cfg.enabled;
    invoke('save_config_cmd', { cfg }).catch(() => {});
  } else if (act === 'quit') invoke('quit_app').catch(() => {});
});

pet.addEventListener('contextmenu', (e) => {
  e.preventDefault();
  showMenu();
});

bubble.addEventListener('contextmenu', (e) => {
  e.preventDefault();
  showMenu();
});

// 点击其他地方关掉菜单
document.addEventListener('pointerdown', (e) => {
  if (!menu.classList.contains('hidden') && !menu.contains(e.target) && !pet.contains(e.target)) {
    hideMenu();
  }
});

// ---------- 拖动 / 点击 ----------

pet.addEventListener('pointerdown', (e) => {
  if (e.button === 2) return;
  if (e.button !== 0) return;
  hideMenu();
  drag = { x: e.screenX, y: e.screenY, moved: false };
  dragging = false;
  pet.classList.add('dragging');
  try {
    panda.setPointerCapture(e.pointerId);
  } catch {}
  e.preventDefault();
});

pet.addEventListener('pointermove', (e) => {
  if (!drag) return;
  const dx = e.screenX - drag.x;
  const dy = e.screenY - drag.y;
  if (!drag.moved && Math.hypot(dx, dy) > 4) {
    drag.moved = true;
    dragging = true;
    invoke('start_drag').catch(() => {});
  }
});

function endDrag() {
  if (!drag) return;
  invoke('end_drag').catch(() => {});
  const wasClick = !drag.moved;
  drag = null;
  pet.classList.remove('dragging');
  if (wasClick && !dragging) requestBubble(false);
  dragging = false;
}

pet.addEventListener('pointerup', endDrag);
pet.addEventListener('pointercancel', endDrag);
window.addEventListener('blur', () => {
  drag = null;
  pet.classList.remove('dragging');
});

// ---------- 气泡点击收起 ----------

bubble.addEventListener('pointerdown', (e) => {
  if (e.button !== 0) return;
  e.preventDefault();
  hideBubble();
});

document.addEventListener('selectstart', (e) => e.preventDefault());
document.addEventListener('dragstart', (e) => e.preventDefault());

// ---------- 事件 ----------

async function refreshImages() {
  let custom = null;
  try {
    custom = await invoke('images');
  } catch {
    return;
  }
  let dirty = false;
  for (const pose of POSES) {
    const next = (custom && custom[pose]) || DEFAULT_ASSETS[pose];
    if (ASSETS[pose] !== next) {
      ASSETS[pose] = next;
      if (pose === currentPose) panda.src = next;
      dirty = true;
    }
  }
  if (dirty) requestResize();
}

// 后端拿不到窗口 / 写不了配置时不要静默失败，直接让熊猫说出来
listen('app:error', (e) => {
  const text = typeof e.payload === 'string' ? e.payload : '出了点问题，再试一次？';
  showBubble(text);
});

listen('config:changed', (e) => {
  cfg = e.payload || cfg;
  if (cfg && cfg.scale) applyScale(cfg.scale);
  if (cfg && POSES.includes(cfg.pose) && cfg.pose !== currentPose) setPose(cfg.pose);
  refreshImages();
});

listen('bubble:due', (e) => requestBubble(Boolean(e.payload)));

listen('images:changed', () => refreshImages());

// ---------- 启动 ----------

(async () => {
  try {
    cfg = await invoke('get_config');
  } catch {
    cfg = null;
  }
  applyScale(cfg && cfg.scale ? cfg.scale : 1);

  try {
    const custom = await invoke('images');
    if (custom) {
      for (const pose of POSES) {
        if (custom[pose]) ASSETS[pose] = custom[pose];
      }
    }
  } catch {}

  const savedPose = cfg && POSES.includes(cfg.pose) ? cfg.pose : 'sit';
  currentPose = savedPose;
  pet.classList.toggle('sleeping', savedPose === 'lie');
  panda.src = ASSETS[savedPose] || ASSETS.sit;
  requestAnimationFrame(() => {
    requestResize();
    sendHitRects();
    invoke('show_pet').catch(() => {});
  });
  setTimeout(sendHitRects, 400);
})();