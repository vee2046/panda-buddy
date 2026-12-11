'use strict';

(() => {
  // Windows 上设置窗口是不透明的（透明窗口在 WebView2 下会白屏 / 点不动），
  // 页面自己铺实色，圆角改成直角，免得四角露出窗口底色。
  if (navigator.userAgent.includes('Windows')) {
    document.documentElement.classList.add('win');
  }

  const invoke = window.__TAURI__.core.invoke;
  const $ = (id) => document.getElementById(id);

  const PRESETS = {
    openai: { endpoint: 'https://api.minimaxi.com/v1/text/chatcompletion_v2', model: 'MiniMax-Text-01' },
    anthropic: { endpoint: 'https://api.minimaxi.com/anthropic', model: 'MiniMax-M3.1-Flash' },
  };
  const DEFAULT_ASSETS = {
    sit: 'assets/panda-sit.png',
    lie: 'assets/panda-lie.png',
    belly: 'assets/panda-belly.png',
  };
  const INTERVAL_MIN = 0.5;
  const INTERVAL_MAX = 600;

  const el = {
    apiKey: $('apiKey'),
    protocol: $('protocol'),
    endpoint: $('endpoint'),
    model: $('model'),
    persona: $('persona'),
    interval: $('interval'),
    scale: $('scale'),
    scaleLabel: $('scaleLabel'),
    quiet: $('quiet'),
    autostart: $('autostart'),
    hint: $('hint'),
    testResult: $('testResult'),
    version: $('version'),
    test: $('test'),
    save: $('save'),
    reset: $('reset'),
  };

  let cfg = null;
  let autostartOnDisk = false;
  let resetArmed = false;
  let hintTimer = null;

  function say(text, kind) {
    el.hint.textContent = text;
    el.hint.className = `hint${kind ? ` ${kind}` : ''}`;
    if (hintTimer) clearTimeout(hintTimer);
    if (kind !== 'error') {
      hintTimer = setTimeout(() => {
        el.hint.textContent = '';
        el.hint.className = 'hint';
      }, 4000);
    }
  }

  function paintScale() {
    el.scaleLabel.textContent = `${el.scale.value}%`;
  }

  function paintPoses(custom) {
    document.querySelectorAll('.pose').forEach((card) => {
      const pose = card.dataset.pose;
      const thumb = card.querySelector('.pose-thumb');
      thumb.src = (custom && custom[pose]) || DEFAULT_ASSETS[pose];
      card.classList.toggle('custom', Boolean(custom && custom[pose]));
    });
  }

  async function refreshPoses() {
    try {
      paintPoses(await invoke('images'));
    } catch {
      paintPoses(null);
    }
  }

  function fillForm(next) {
    cfg = next;
    el.apiKey.value = next.apiKey || '';
    el.protocol.value = next.protocol === 'anthropic' ? 'anthropic' : 'openai';
    el.endpoint.value = next.endpoint || '';
    el.model.value = next.model || '';
    el.persona.value = next.persona || '';
    el.interval.value = String(next.interval ?? 20);
    el.scale.value = String(Math.round((next.scale || 1) * 100));
    el.quiet.checked = Boolean(next.quietNight);
    paintScale();
  }

  /** Reads the form into a config object; throws a readable message if invalid. */
  function draft() {
    const endpoint = el.endpoint.value.trim();
    const apiKey = el.apiKey.value.trim();
    if (apiKey && !/^https?:\/\/\S+$/i.test(endpoint)) {
      throw new Error('接口地址要以 http:// 或 https:// 开头');
    }

    const interval = Number(el.interval.value);
    if (!Number.isFinite(interval) || interval < INTERVAL_MIN || interval > INTERVAL_MAX) {
      throw new Error(`间隔要在 ${INTERVAL_MIN}–${INTERVAL_MAX} 分钟之间`);
    }

    const preset = PRESETS[el.protocol.value] || PRESETS.openai;
    return {
      ...(cfg || {}),
      apiKey,
      protocol: el.protocol.value,
      endpoint: endpoint || preset.endpoint,
      model: el.model.value.trim() || preset.model,
      persona: el.persona.value.trim(),
      interval,
      scale: Number(el.scale.value) / 100,
      quietNight: el.quiet.checked,
      autostart: el.autostart.checked,
    };
  }

  async function save(options = {}) {
    let next;
    try {
      next = draft();
    } catch (err) {
      say(err.message, 'error');
      throw err;
    }

    const saved = await invoke('save_config_cmd', { cfg: next });
    fillForm(saved);

    if (el.autostart.checked !== autostartOnDisk) {
      try {
        await invoke('set_autostart', { enabled: el.autostart.checked });
        autostartOnDisk = el.autostart.checked;
      } catch (err) {
        say(String(err), 'error');
      }
    }

    if (!options.quiet) say('已保存，桌面上的崽崽立刻按新设置来。');
    return saved;
  }

  // ---------- 交互 ----------

  el.scale.addEventListener('input', paintScale);

  el.protocol.addEventListener('change', () => {
    const preset = PRESETS[el.protocol.value];
    const current = el.endpoint.value.trim();
    const known = Object.values(PRESETS).some((p) => p.endpoint === current);
    if (!current || known) {
      el.endpoint.value = preset.endpoint;
      el.model.value = preset.model;
    }
  });

  document.querySelectorAll('.pose').forEach((card) => {
    const pose = card.dataset.pose;

    card.querySelector('.pose-pick').addEventListener('click', async () => {
      try {
        const url = await invoke('pick_image', { pose });
        if (url) {
          card.classList.add('custom');
          card.querySelector('.pose-thumb').src = url;
          say('换好了，立刻生效。');
        }
      } catch (err) {
        say(String(err), 'error');
      }
    });

    card.querySelector('.pose-reset').addEventListener('click', async () => {
      try {
        await invoke('clear_image', { pose });
        card.classList.remove('custom');
        card.querySelector('.pose-thumb').src = DEFAULT_ASSETS[pose];
        say('已恢复默认形象。');
      } catch (err) {
        say(String(err), 'error');
      }
    });
  });

  el.test.addEventListener('click', async () => {
    let next;
    try {
      next = draft();
    } catch (err) {
      say(err.message, 'error');
      return;
    }
    if (!next.apiKey) {
      el.testResult.textContent = '先填 API Key';
      el.testResult.className = 'status bad';
      return;
    }

    el.test.disabled = true;
    el.test.textContent = '测试中…';
    el.testResult.textContent = '';
    el.testResult.className = 'status';
    try {
      const line = await invoke('test_ai', { cfg: next });
      el.testResult.textContent = line;
      el.testResult.className = 'status ok';
    } catch (err) {
      el.testResult.textContent = String(err);
      el.testResult.className = 'status bad';
    } finally {
      el.test.disabled = false;
      el.test.textContent = '测试连接';
    }
  });

  el.save.addEventListener('click', () => save().catch(() => {}));

  el.reset.addEventListener('click', async () => {
    if (!resetArmed) {
      resetArmed = true;
      el.reset.textContent = '再点一次确认';
      setTimeout(() => {
        resetArmed = false;
        el.reset.textContent = '恢复默认';
      }, 4000);
      return;
    }
    resetArmed = false;
    el.reset.textContent = '恢复默认';
    try {
      const next = await invoke('reset_config');
      fillForm(next);
      say('已恢复默认设置（自定义形象保留）。');
    } catch (err) {
      say(String(err), 'error');
    }
  });

  $('close').addEventListener('click', () => invoke('close_settings').catch(() => {}));
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') invoke('close_settings').catch(() => {});
  });

  // ---------- 启动 ----------

  (async () => {
    try {
      const [loaded, autostart, version] = await Promise.all([
        invoke('get_config'),
        invoke('get_autostart').catch(() => false),
        invoke('app_version').catch(() => ''),
      ]);
      fillForm(loaded);
      autostartOnDisk = Boolean(autostart);
      el.autostart.checked = autostartOnDisk;
      el.version.textContent = version ? `v${version}` : '';
      refreshPoses();
    } catch (err) {
      el.hint.textContent = `读取设置失败：${err}`;
      el.hint.className = 'hint error';
    }
  })();
})();