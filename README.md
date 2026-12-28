# Nexio 课程表推送（AstroBox 插件）

把 **Nexio 课程表** 的 JSON 课表文件导入 [AstroBox](https://abox.run)，一键推送到
小米手环 / 手表端的「Nexio课程表」快应用（[MI Band Pro 工程](../MI%20Band%20Pro)，
包名 `com.haooz.chedule`）。没有现成的课表文件也没关系：插件里有「新建课表」页面，
所有内容都用输入框填，直接在插件内建出一份 v4 整表 JSON。手环端打开课程表应用时，
插件也会自动响应它的拉取请求；反过来也能**从手环里把已同步的课表提取出来**，
存成 JSON 文件或再推送到别的设备。

Rust 编写，支持导入 v4 整表 JSON 与 WakeUp 等应用导出的课表 ICS（极简解析：周循环 RRULE / BYDAY / UNTIL / COUNT）。基于 AstroBox 插件模板
[AstroBox-NG-Plugin-Template-Rust](https://github.com/AstralSightStudios/AstroBox-NG-Plugin-Template-Rust)，
编译为 `wasm32-wasip2` 组件（WIT 绑定来自 crates.io 的 [`astrobox-ng-wit`](https://crates.io/crates/astrobox-ng-wit) 0.4，
，V4 `psys-world-v4` / `api_level 4`）。

## 工作原理

```
用户 ──「导入课表 JSON」──> dialog::pick_file 选择文件
                              │ schedule.rs 校验 + 归一化（补 protocol/version/action/sentAt）
                              ▼
                        内存中保存整表 JSON
                              ▲
用户 ──「新建课表」──────> 输入框逐项设置（ui_editor.rs）
                              │ creator.rs 生成 v4 整表 JSON → schedule::import_str 归一化
                              │
用户 ──「推送到手环」──────> device::get_connected_device_list
                              │ chunk.rs：≤16 KiB 一条整包；更大自动切成 ≤3 KiB 的分片
                              │ interconnect::send_qaic_message(addr, "com.haooz.chedule", …) 逐片发送
                              ▼
        手环端快应用 sync.js 把分片按 id 重组为 v4 整表 → 渲染 + 写缓存

手环端打开应用 ── action=request ──> register_interconnect_recv 注册的
                                      on_event(InterconnectMessage) → 自动回推整表（同样走分片）

用户 ──「从手环获取课表」──> send_qaic_message(addr, pkg, {action:"export"})
                              │ 手环 sync.js 把本地缓存（storage）的整表回传
                              ▼
       {action:"export", ok:true, payload:<v4 整表>} → schedule::import_snapshot
                              │ 保留原 sentAt（周次校准基准不被打乱）
                              ▼
        摘要展示 + 「保存 JSON 文件」（dialog::save-file-*）或再推送到其它设备
```

通信协议与手环端 `src/common/sync.js` 的约定一致（v4 整表，唯一支持的形态），
字段结构与手机端 NexioSchedule APK 的 `WatchPayload.buildFullJson` 相同。
提取方向要求手环端 rpk **2.0.6（versionCode 206）及以上**：这一版同时包含
`action=export` 回传、「正在回传课表」浮层与进度兜底。

推送方向：整表 JSON 的 UTF-8 字节数 **不超过 16 KiB** 时仍是一条整包消息（旧版手环端照常可用）；
**超过 16 KiB** 时插件自动改走协议 v4.1 的 `action=chunk` 分片，由手环端 `sync.js` 的
`acceptChunk` 重组。分片接收是手机端一直在用的既有能力（不是 rpk 2.0.9 才新增）；
本仓库参考的 rpk **2.0.9 及以上**在分片进度显示和断链清理上最完整，建议搭配使用。

## 使用

1. 手环上已安装「Nexio课程表」rpk（**≥ 2.0.6 / 206**；大课表分片推荐 **≥ 2.0.9**），AstroBox 已连接手环
2. 把本插件 `dist/Nexio课程表推送器.abp` 通过 AstroBox 安装
3. 打开插件页面 → 在「课表文件」卡选择格式（课表 JSON / 课表 ICS）→ 点「选择文件」选文件（可用本仓库 `sample-schedule.json` 试）
4. 检查摘要（课程数 / 学期开始 / 周数 / 假期），点「推送到手环」
5. 手环上打开课程表应用查看；之后每次打开应用它都会自动向插件拉最新数据

### 在插件里新建课表（不用准备文件）

1. 首页「手动创建课表」卡 → 点「新建课表」（草稿会保留，可「继续编辑课表」）
2. 基本信息**全部是输入框**：课表名称、开学日的年 / 月 / 日、总周数、当前周、
   上午 / 下午 / 晚上节数（每个框下面都写了取值范围）
3. 「+ 添加课程」→ 每门课用输入框填名称、地点、教师、星期（`1`–`7` 或 `周一`…`周日`）、
   开始节、结束节、起始周、结束周、周类型（`每周`/`单周`/`双周` 或 `0`/`1`/`2`）；
   「自定义开始 / 结束时间」两框都填 `HH:MM` 才按自定义时间算，留空就是按节次
4. 回到课表页点「生成课表并载入」——生成的是标准 v4 整表，走与导入文件完全相同的
   校验与归一化，随后就能「推送到手环」或「保存课表 JSON 文件」

> 数字框边打字边容错：暂时不是数字就先不改状态（不会打断输入），超范围会自动夹住
> （如总周数超 30 变 30、2 月只到 28/29 号）；真正的错误（课程名为空、节次超过每天节数、
> 自定义时间写错）在点「生成课表并载入」时逐条提示，指明是第几门课。
>
> 每天节次固定 40 分钟 + 10 分钟课间，上午 08:00、下午 14:00、晚上 19:30 起
> （课程可改用自定义时间）。

### 从手环获取课表（反向提取）

1. **先在手表上打开「Nexio课程表」**——快应用的 interconnect 通道只在应用运行时通
2. 在插件页「目标设备」里选中那台手环 → 点「从手环获取课表」
3. 手环回传本地缓存后，页面显示摘要（课程 / 假期 / 逐日覆盖），并出现「保存 JSON 文件」
4. 点「保存 JSON 文件」选择保存位置；提取到的课表同时成为当前待推送数据，
   可以直接「推送到手环」换到另一台设备

> 导出的 `sentAt` 保留手环里的原值：它是手环推算教学周的校准基准，改写成当前时间会让
> 周次整体错位（单双周跟着翻转）。12 秒没有回包会提示「请先在手表上打开课程表应用」。
>
> 导入的课表保存在插件内存中，AstroBox 重启后需重新导入（或从手环再提取一次）。

## 课表 JSON 格式（v4 整表）

顶层字段：

| 字段 | 说明 |
| --- | --- |
| `protocol` | 固定 `nexio.schedule`（缺失时插件会补上，写了别的值会被拒绝） |
| `version` | 固定 `4`（插件统一写 4） |
| `action` | `replace` 整表覆盖（默认）或 `clear` 清空；`export` 仅用于提取请求，不是课表数据 |
| `schedule_name` | 课表名称（兼容 `scheduleName`） |
| `settings.class_start_time` | 开学日 `YYYY/MM/DD`，手环据此推算教学周，**必填** |
| `settings.total_weeks` / `current_week` | 总周数 / 推送时的教学周 |
| `settings.morning_sections` 等 | 上/下/晚节数 |
| `times` | 节次时间表 `morning/afternoon/evening → {节次: "HH:MM-HH:MM"}` |
| `courses` | 课程数组（缺失则拒绝） |
| `holidays` | 假期 / 调休数组，调休优先用 `followDate`（绝对日期）换课 |
| `overrides` | （v4.1 可选）逐日裁决覆盖表，条目含 `date`/`holiday`/`holidayName`/`weekday`/`week`/`courses`；手环命中该日整日采用，未覆盖日期按 v4.0 推算。插件原样透传，非法形态归一为空数组 |

课程字段：`dayOfWeek`（1=周一…7=周日）、`startSection`/`endSection`（全局节次号）、
`startWeek`/`endWeek`、`weekType`（0 全周 / 1 单周 / 2 双周）、`selectedWeeks`（非空时优先）、
`isCustomTime` + `customStartTime`/`customEndTime`、`location`、`teacher`。

「新建课表」生成的就是上面这份结构：`times` 按上午 08:00 / 下午 14:00 / 晚上 19:30
起、每节 40 分钟 + 10 分钟课间推出来，`holidays` 为空数组。

## 提取协议（action=export）

与推送方向相反：插件向手环要数据，手环把本地缓存回传。

```jsonc
// 插件 → 手环
{ "protocol": "nexio.schedule", "version": 4, "action": "export",
  "reason": "astrobox-plugin", "sentAt": 1760000000000 }

// 手环 → 插件（有课表）
{ "protocol": "nexio.schedule", "version": 4, "action": "export", "ok": true,
  "sentAt": 1760000000000,            // 回包时刻（本机时钟，仅诊断用）
  "savedAt": 1760000000000,           // 手环最后一次写入缓存的时刻
  "payload": { /* 与上面同一套 v4 整表，holidays 用 date/endDate */ } }

// 手环 → 插件（没有课表 / 已 clear）
{ "protocol": "nexio.schedule", "version": 4, "action": "export",
  "ok": false, "error": "no_schedule", "sentAt": 1760000000000 }
```

插件收到 `ok:true` 后走 `schedule::import_snapshot`（与导入文件同一套校验，但**保留
`payload.sentAt`**），因此提取出来的 JSON 再推回手环时周次仍然对得上。
`ok:false` 会立刻提示「手环里没有已缓存的课表」，不必等 12 秒超时。

### 消息信封与 hex 载荷（1.1.1 / 1.1.2 修掉的两个坑）

手环端发消息是 `connect.send({ data: body })`，QAIC 桥接层会把 send 的参数整体
序列化，于是插件端 `interconnect-message` 拿到的字符串是 **`{"data":{…}}`**
（有时是 `{"data":"{…}"}`）而不是裸的协议包。1.1.0 只在顶层找 `protocol`，
结果手环的每一条消息都被判成「非课表协议」丢掉：手环按 4s/8s/16s 退避重试到放弃，
插件这边一直等回包 → 界面卡住。

**更关键的实机形态**（AstroBox 日志 08:23:35）：
```jsonc
{ "addr": "20:25:CC:78:53:93",
  "payloadHex": "7b2270726f746f636f6c223a226e6578696f2e7363686564756c6522…" }
```
宿主把 interconnect 的二进制载荷 **hex 编码**后放在 `payloadHex` 里，28 KB 的导出回包
就是 56 KB 的 hex 字符串。1.1.1 只剥 JSON 信封，仍认不出它，所以「点了没反应」。

`push::unwrap_message` 现在三条路一起走：
1. `data` / `payload` / `message` / `msg` / `body` / `content` / `text` 逐层剥（≤ 4 层）
2. `payloadHex` / `payload_hex` 十六进制解码 → UTF-8 → JSON（大小写、空白都容忍）
3. 仍认不出时把截断后的原文写进日志，下次直接看现场

导出回包里的 `payload` 同样支持「对象」和「二次编码的字符串」两种形态。

> 手环端 rpk **2.0.6 / versionCode 206** 起回传体验完整：回传期间手环会盖一层
> 「正在回传课表」浮层（蓝圈白箭头 + 进度条），并用 600ms 兜底收尾
> （`connect.send` 的 success 回调在实机上不一定回来，不能只等回调）。

## 分片推送协议（action=chunk，大课表）

与手机端 NexioSchedule 的发送方式一致（对应 rpk `src/common/sync.js` 的 `acceptChunk`）：

- **整包优先**：`json.len() ≤ 16 * 1024`（UTF-8 字节）时只发一条原始整表 JSON，行为与旧版完全相同。
- **超过 16 KiB 自动分片**：按 UTF-8 字符边界切成每片 ≤ 3 KiB（`3072` 字节，绝不切碎多字节字符或 emoji），
  每片再包一层 JSON 信封逐条调用 `send_qaic_message`：

```jsonc
{
  "protocol": "nexio.schedule",
  "action": "chunk",                 // 不是 replace，也没有 version 字段
  "chunk": {
    "id": "abmbz3k4x2a",            // 每次推送新生成：ab + 毫秒时间戳(36进制) + 进程内序号(36进制)
    "i": 0,                          // 本片序号，从 0 开始
    "n": 9,                          // 本次总片数
    "total": 27431                   // 原始整表文本的 JS 字符串长度（UTF-16 码元数），不是字节数！
  },
  "text": "{\"protocol\":\"nexio.schedule\",…" // 本片原文
}
```

手环端约定与插件的对应实现：

1. **`total` 必须是 UTF-16 码元数**（Rust `text.encode_utf16().count()`），与手环 JS 的 `text.length` 对齐；
   写成 UTF-8 字节数或 Unicode 字符数（遇到中文/emoji 都会不一致）会被判「分片不完整 x/y 字符」。
2. **串行发送**：插件等上一片 `send_qaic_message` 返回成功后才发下一片；任一片失败立即停止，
   推送结果里会标出「第 at/n 片发送失败」。剩余半包由手环端清理，下次推送换新 `id` 重新开始。
3. **手环端 6 秒窗口**：`acceptChunk` 从该 `id` 首次建链起计时（`createdAt`），超过 6000ms 的旧链
   在收下一片或页面 `onShow` 时被清掉并报「分片超时」；重试时不要复用旧 `id`。
4. **重组校验**：手环端按 `i` 落位（允许乱序/重复覆盖），收齐后按 0…n-1 拼接并校验 `text.length === total`，
   通过后才交给 `applyPhonePayload` 渲染写缓存。
5. **响应手环拉取与批量推送**：`push_to_all`、`push_to_device` 都复用同一套 `send_schedule`，
   所以手环打开应用触发 `action=request` 的自动回推也支持大课表。

## 构建

```bash
rustup target add wasm32-wasip2   # 需要 Rust + Python 3
python scripts/build_dist.py --release --package
```

产物在 `dist/`：`nexio_band_sync.wasm`、`manifest.json`、`icon.png`，以及可直接
安装的 `Nexio课程表推送器.abp`。

测试（课表解析 / 手建课表 / 分片编码与模拟手环重组，宿主 target，共 70 项）：

```bash
cargo test --target x86_64-pc-windows-gnu
```

## 权限

`manifest.json` 声明：

- `device` — 获取已连接设备列表
- `interconnect` — 向手环快应用发送消息（推送整表、发起 `action=export` 提取）
- `register_interconnect_recv` — 接收手环发来的 `request` / `export` 回包

## 目录结构

```
Cargo.toml            # 依赖 astrobox-ng-wit 0.4（tracing-appender 锁 0.2.3，0.2.5 在 wasip2 上编译不过）
manifest.json         # 插件清单（api_level 4，entry = nexio_band_sync.wasm）
.cargo/config.toml    # 默认 target = wasm32-wasip2
scripts/build_dist.py # 构建打包脚本（cargo metadata 强制按 UTF-8 解码，中文 description 不会炸）
src/lib.rs            # 入口：lifecycle + event_v3（on_event / on_ui_event_v3 / on_ui_render）
src/ui.rs             # 首页 UI（ui Builder API）、页面分发与按钮流程
src/ui_editor.rs      # 「新建课表」页与单课编辑页：全输入框、事件载荷解析、宽容写入
src/creator.rs        # 手建课表的草稿模型 → v4 整表 JSON（节次时间表、日期、校验 + 单元测试）
src/chunk.rs          # 大课表分片推送：>16 KiB 自动切 ≤3 KiB 片、action=chunk 信封、UTF-16 total、id 生成
src/push.rs           # 设备发现、接收注册、推送、响应 request、发起导出与接收 export 回包
src/schedule.rs       # v4 整表 JSON 的校验 + 归一化（含 snapshot 保留 sentAt、单元测试）
src/state.rs          # 全局状态（已导入课表、导出快照、手建课表草稿、当前页面、UI 文案）
sample-schedule.json  # 示例课表，可直接导入测试
template/             # 上游模板克隆（仅参考，构建不需要）
```

## 界面结构

| 页面 | 作用 |
| --- | --- |
| 首页 | 目标设备选择 / 刷新、课表文件（JSON·ICS）导入与摘要、手动创建课表入口、从手环获取、推送、保存 JSON |
| 新建课表 | 基本信息（名称、开学年月日、周数、每天节数，全是输入框）+ 课程列表（点行编辑、右侧删除）|
| 编辑课程 | 名称 / 地点 / 教师 + 星期 / 节次 / 周次 / 周类型 + 自定义时间，全是输入框 |

页面切换只改 `state.page` 再 `ui::render` 重绘，不依赖宿主的原生 Tab / Select 控件。
视觉上沿用即时设计稿的参考：深色底 + 大圆角卡片 + 白色大字号课程名 / 次要信息小字，
尺寸与字号按插件面板（而非 384×510 设计稿）缩放；卡片列表在首页、课表页上统一。

## 备注（排错记录）

- **首次打包安装失败**：最初按 api_level 3（旧接口集 `psys-world-v3`）构建。AstroBox
  对 api_level 2/3 用旧 wasmtime、api_level 4 用新 wasmtime（双运行时）；当前 rustc
  （stable 1.99.1 / nightly 1.101）为 wasm32-wasip2 发出的 WASI 导入是
  `wasi:*@0.2.12`，只有新运行时（wasmtime 48，其 wasmtime-wasi 自带 0.2.12）能实例化，
  旧运行时给不了 → 安装失败。改用 astrobox-ng-wit 0.4 + api_level 4（与官方 V4 插件
  同构）后组件导入 `astrobox:psys-host-v4`、导出 `astrobox:psys-plugin-v4`，
  与参考插件完全一致。
- V4 接口差异：宿主函数全 async、参数收 `String`（非 `&str`）、错误为
  `result<_, string>`、`pick-file` 返回 `result<pick-result, string>`；插件侧 Guest
  方法直接 `async fn`，不再需要 `wit_future::new()` + `FutureReader` 样板。
- 排错工具：`wasm-tools component wit xxx.wasm` 可直接看组件导入/导出的 world 与
  wasi 版本，和已知能装的 .abp 对比即知差异。
- 手环端协议细节见 MI Band Pro 工程 `src/common/sync.js` 头部注释。
- **1.0.3 手建课表踩的坑**：
  - 全部字段都用宿主原生 `INPUT`，并用 **`default-value`（非受控）** 渲染：
    宿主把 `value` 当受控值处理，插件一旦在打字时重绘，React 会把值刷回旧值、
    光标也会跳走——表现就是「框里点了也打不进字」。现在输入事件只写状态、**不重绘**。
  - 输入框的父容器不能挂点击事件：那会把点击抢走并触发重绘（同样导致打不进字）。
    文本字段因此不再用 `show_dialog(INPUT, …)` 弹窗，全部内联输入框。
  - 设备列表的 15 秒定时刷新只在首页重绘，避免用户正在别的页面打字时被重建输入框。
  - 长页面必须放进 `ScrollArea`：新建课表页字段多，若沿用首页那种「一屏 `Div`＋
    `height_full`」，底部按钮会被裁掉、点不到。
- **构建脚本的编码坑**：`build_dist.py` 早期 `subprocess.run(text=True)` 在中文 Windows
  上按 GBK 解码 `cargo metadata` 的 UTF-8 输出 → `UnicodeDecodeError`。现在显式
  `encoding="utf-8"`，Cargo.toml 的中文 description 也能正常写。
- **1.0.4 大课表分片推送（action=chunk）**：
  - 超过 16 KiB 的课表以前整包一条塞给 `send_qaic_message`，手环端只收到半截 JSON 或完全收不到；
    现在自动按协议 v4.1 切片、逐片等待发送成功，结果文案会提示「大课表分 N 片发送」。小课表（≤16 KiB）仍整包一条，
    不改变旧行为。
  - 最容易踩的坑是 `total`：必须填 JS 字符串长度即 **UTF-16 码元数**，不是 `json.len()`（UTF-8 字节）。
    中文差 3 倍、emoji 差 4 倍，手环端会直接报「分片不完整」；`chunk.rs` 的 `utf16_len` 负责换算，
    测试用中文 + emoji + 代理对覆盖了切片不拆分多字节/代理对以及长度一致。
  - 手环端会把每个片子的 `text` 当纯文本拼回整表 JSON 再解析，所以 `text` 里是转义后的原文片段（含引号/emoji），
    单片的信封 JSON 本身也保持紧凑（测试覆盖最坏转义情况仍远低于传输上限）。
  - 手环端 6 秒计时从建链起算而非「距上一片」，分片必须紧接着串行发完；失败时插件不重试旧链，下一次推送用新 id。
