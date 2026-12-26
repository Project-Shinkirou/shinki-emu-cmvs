# CMVS

ShinkiEMU 的 CMVS 核心。独立入口 crate 导出 `shinki_emu_query`，静态注册用 `cmvs_query`。

## 支持的行为

- 游戏识别：检查游戏根目录和 `data/pack` 下的 CPZ5 标头，不依赖作品名。
- 配置：`cmvs.profile.json`（`shinki.emu.cmvs.profile.v2`），有序 `archives` 和 `loose_files`；入口脚本默认 `start.ps3`，从 `cmvs.cfg` 的 `SCRIPT_INIT_PATH` 建立 slot 0。
- 资源：只读挂载 CPZ5，PB3 图像解码，脚本、纹理和八个原生搜索域按槽号与归档索引顺序查找。
- 脚本：PS2A VM，原生调度器、返回码弹栈、0–3 号 script frame、128 个 Shift-JIS 全局字符串，以 60 Hz 逻辑 tick 运行。
- 渲染：原生核心支持独立设置渲染尺寸，保持脚本坐标和宽高比。Manager 提供 GPU 场景与原生栅格服务时，普通精灵和文字由宿主合成，独立静态贴图可使用加载时超分。组合遮罩的中间层、投影网格和交叉淡化保留 RoukakuEngine 离屏合成。没有宿主 GPU 时仍可通过 CPU 帧租约显示。Web 沿用原有 CPU 路径。
- 文字：12 个原生文字槽，包含禁则、ruby、描边、渐变和自定义字形。所有平台用同一个纯 Rust 字形光栅器按原引擎 `GetGlyphOutlineA(GGO_GRAY4_BITMAP)` 的规则生成字形：字体自带 TrueType 指令在像素字号上对齐网格，4×4 子像素采样得到 17 级覆盖率；墨迹外框、等宽 DBCS 双倍字宽和 600 字重的合成加粗按 GDI 规则处理，字宽与 GDI 一致。灰度位图与 GDI 并不逐像素相同：以 MS Gothic 12–48 px 全部 7494 个 CP932 字符对比，着墨像素平均相差 0.05–0.43 级，外框位置和尺寸一致的字形占 64–88%。字体从系统字体（Android 另扫 `/system/fonts`）按族名匹配；未安装时与 GDI 字体映射一样替换，替换为核心内置的 Noto Sans JP（OFL）。
  显示时按实际渲染倍率和像素相位重采样字体轮廓，沿用原生字格位置、裁剪和字宽。外字仍使用原来的位图，VM 可读的字格和图集像素也保持原样。文字在最终场景中按覆盖率做线性光混合，其他绘制命令保留原有混合方式。
- 音频：交替 BGM、交叉淡化、淡出、语音和音效，支持 MV2、MP3、PCM WAV 解码和变速。MP3 用 symphonia 解码，并复现原引擎经 ACM MPEG Layer-3 编解码器的可见行为：`acmStreamSize` 长度、8192 字节输入缓冲、每次最多 32 KiB 输出、帧需看到下一帧头才解码，以及不发送 END 时末尾缓冲帧不输出。混音输出为 48 kHz 立体声。OpenHarmony 的动态核心直接打开 SDK 的 OHAudio renderer，使用设备呈现时钟，等待尾音播完；其他平台经 SDK 的 CPAL 后端。设备不可用、运行中失效或播放停滞时，上报音频错误，不触发宿主取消，也不切到静音输出。支持 SDK 时钟空音频端点的原生构建仅在显式传入 `--audio-device nullaudiodevice` 时启用该测试端点，保留解码、混音和时间推进。
- 视频：CMV 与 MGV 播放；启用 `video` 特性后通过 SDK 解码视频。MGV 按该段影片已经呈现的音频帧推进，不计入队列等待、欠载填零或上一段影片的音频。
- 存档：原生 cmd693/694 存读档、系统存档、存档目录和缩略信息；损坏的候选存档不会覆盖当前状态。
- 输入与窗口：确认键（Enter、Space、小键盘 Enter、主指针按钮）的按下和释放锁存，以及 skip/auto 模式；窗口标题和 ICO 图标经 window service 设置。
- 设置：按原生 `CONFIG_PUT/REG` 读取 INI（CP932 或 UTF-16LE）；原引擎写在 `HKCU\Software\<REG>`（32 位视图）的值改存游戏目录 `.shinki/cmvs/registry.json`，键名、值名与 DWORD/字符串类型保持原样，键不存在时回落到 INI，与原引擎一致。核心不写回。
- 会话：VM、场景和媒体在 owner 线程上运行。宿主取消时通知 VM 停止，并唤醒等待队列容量或命令的音频线程。关闭时依次回收各 owner。同一进程同时只允许一个会话。

## 构建

```sh
cargo check -p shinki-emu-cmvs --all-targets --locked
cargo test -p shinki-emu-cmvs --locked
cargo test -p shinki-emu-cmvs --locked --lib static_initialize_preserves_the_installed_host_subscriber
cargo test -p shinki-emu-cmvs --locked --lib --features dynamic-plugin-export dynamic_initialize_installs_module_bridge_and_rejects_sink_replacement
cargo build --locked --release -p shinki-emu-core-shinki-emu-cmvs
```

核心不依赖 Win32。各平台共用同一套文字、MP3 和设置实现，存档仍在原引擎的 `game/save/` 位置和格式。

独立核心支持 Windows x64、Linux x64、macOS x64/arm64 和 Android x64/arm64。iOS 宿主用 `cmvs_query` 集成，保持 `video` 启用。

OpenHarmony 宿主用 DevEco native SDK 构建同一入口和 FFmpeg 特性。核心内置 OFL 授权的 Noto Sans JP，系统字体缺失时仍可渲染文字。

独立入口 crate 启用 `dynamic-plugin-export`，在独立模块中安装诊断回调桥。静态集成不启用这个 feature，校验宿主诊断 header、emit 和 flush 后沿用进程的 tracing 订阅器。无效诊断参数返回 ABI 错误，不破坏已完成的初始化；初始化及后续失败仍走原生 ABI 错误和宿主诊断通路。

创建场景的测试需要硬件 GPU。游戏原始文件、密钥和解码产物不进仓库。
