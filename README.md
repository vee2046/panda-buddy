# 熊猫崽崽 · Panda Buddy

一只趴在桌面上的大熊猫幼崽。它不定时冒出一个气泡，说一句安慰打工人的话；气泡不会自己消失，你点一下它才收起来。

真实熊猫照片、透明无边框、可拖动、可缩放、右键即设置，macOS / Windows 都能装。

## 长什么样

![气泡](docs/preview-bubble.png)

![三种姿势](docs/preview-desk.png)

![设置](docs/preview-settings.png)

## 它能做什么

- **定时冒气泡**：默认 20 分钟一句，间隔自己改（0.5 分钟起，想 30 秒一句也行）。00:00–07:00 可以设成不打扰。
- **点了才消失**：气泡一直挂着，直到你点它；收起来时姿势不动。
- **三种姿态**：正面趴着、趴窝抬头、四脚朝天。右键菜单里「换个姿势」自己轮换，图和窗口大小都对齐，切换不跳。
- **安慰话从哪来**：留空 API Key 就用内置的 50 句，全程不联网；填了 Key 就让模型按你写的人设现编。
- **接 MiniMax 或任何兼容接口**：OpenAI 协议、Anthropic 协议两套都支持，地址和模型随便填，设置里有「测试连接」，连不上一眼看见原因。
- **AI 角色可改**：那段人设改成吐槽型、撒娇型、客服型都行。
- **图片可换**：三种姿态都能换自己的图，选完立刻生效，重启也在。
- **桌面上的操作**：拖住熊猫挪位置；设置里调大小（50%–180%，缩到 50% 时字号也不会糊成小点）；右键出菜单；点气泡收起。
- **托盘常驻**：Windows 右下角、macOS 顶栏都有图标，鼠标悬停能看到还有几分钟冒下一句；菜单里能冒一句 / 静音 1 小时 / 暂停 / 设置 / 回到右下角 / 退出。
- **开机自启**（可选），**单实例**：重复打开只会把桌面上那只叫出来，不会变成两只。

## 安装

去 [Releases](https://github.com/vee2046/panda-buddy/releases) 下对应系统的包：

- Windows：`PandaBuddy_x.y.z_x64-setup.exe`
- macOS（Apple Silicon）：`PandaBuddy_x.y.z_aarch64.dmg`

macOS 首次打开如果提示「无法验证开发者」，右键点 App → 打开，或在「系统设置 → 隐私与安全性」里点「仍要打开」。

## 设置项

右键熊猫，或者点托盘图标 → 设置。

| 项目 | 说明 |
| --- | --- |
| API Key | 留空 = 只用内置台词；填了才联网 |
| 接口协议 | OpenAI 兼容 / Anthropic 兼容 |
| 接口地址 | MiniMax 官方地址已预填，也可换 DeepSeek、本地 Ollama 等 |
| 模型 | 例如 `MiniMax-Text-01`、`MiniMax-M3.1-Flash` |
| 测试连接 | 用当前填的内容试一句，不保存也能测 |
| 形象 | 三种姿态各自可换图，推荐透明底 PNG |
| AI 角色设定 | 决定它说话的味道 |
| 间隔 | 分钟，0.5–600 |
| 尺寸 | 50%–180% |
| 免打扰 | 00:00–07:00 不冒泡 |
| 开机自动出现 | 写进系统登录项，随时可关 |

配置存在本地：macOS `~/Library/Application Support/com.pandabuddy.desktop/config.json`，Windows `%APPDATA%\com.pandabuddy.desktop\config.json`。写入是「临时文件 + 原子替换」，断电不会留下半个文件；文件损坏时会退回默认配置继续启动，而不是打不开。

## 技术架构

壳是 **Tauri 2**（系统 WebView + Rust），不是 Electron。

| 模块 | 职责 |
| --- | --- |
| `src-tauri/src/config.rs` | 配置结构、取值校验与钳制、原子写入、旧文件兜底 |
| `src-tauri/src/ai.rs` | OpenAI / Anthropic 两套协议的请求构造与响应解析、错误归类、一次重试 |
| `src-tauri/src/scheduler.rs` | 冒泡节奏（暂停 / 继续 / 静音 / 改间隔立刻生效） |
| `src-tauri/src/placement.rs` | 多显示器定位，按工作区避开 Dock / 任务栏，屏幕拔了也能把熊猫找回来 |
| `src-tauri/src/hit.rs` | 点击穿透：只在鼠标、窗口位置或命中区域变化时重算 |
| `src-tauri/src/commands.rs` | 前端可调用的命令，全部带可读错误信息 |
| `src/` | 两个 WebView 页面：桌面上的熊猫、设置面板 |

几个具体做法：

- 气泡的圆角矩形和那个圆钝的小尾巴是**一条闭合 SVG 路径**，不是两层拼的，所以没有接缝；尾巴实时对准熊猫头顶。
- 气泡锚点按姿态实测的头部比例走，短身材姿态也不会「气泡飘走」。
- 拖动走系统原生 `start_dragging`，松手位置写回配置；恢复位置时若那块屏幕已经不在，自动回到右下角。
- 窗口为了气泡和菜单会长高，命中判断用的是「自己记账的窗口原点和页面持续校正的命中区域」——系统在刚 resize 完的瞬间会报旧窗口位置，直接采信就会出现「点了没反应」。
- 设置面板的保存条固定在底部，内容再长也不用先滚到底才能保存。
- 前端只通过固定的一组命令与 Rust 通信，没有开任意文件读写权限。

## 质量保障

- `cargo fmt --check`、`cargo clippy -D warnings`、`cargo test` 是 CI 的必过门禁。
- 34 个单元测试覆盖：配置校验与原子写入、两套协议的 URL 与响应解析、节奏调度、多屏可见性判断、命中矩形。
- CI 在 macOS 与 Windows 上分别产出 dmg 与 nsis 安装包。

## 自己构建

需要 Node 20+ 和 Rust（stable）。

```bash
npm ci
npm run dev          # 开发调试
npm run build:mac    # macOS：app + dmg
npm run build:win    # Windows：nsis 安装包
```

产物在 `src-tauri/target/release/bundle/`。

## 隐私

- 不填 API Key：不发起任何网络请求。
- 填了 Key：只有到你自己填的那个接口地址的一次请求，内容是你的角色设定 + 一句固定的触发语。
- Key 存在本地配置文件里（明文，和绝大多数桌面工具一致）。介意的话用一把单独的、限额的 Key。

## 已知限制

- macOS 包只出了 arm64；Intel 机器需要自行构建。
- 没有做代码签名，首次打开需要右键「打开」。
- 还没接自动更新，升级要手动下新包。
- Windows 包由 CI 构建，未在真机上长期跑过。

## 许可

MIT。熊猫照片来自公开素材，仅作个人桌面装饰使用。