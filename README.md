# ET & DPS IO

[![reader-tests](https://github.com/sdbzd/et-dps-io/actions/workflows/test.yml/badge.svg)](https://github.com/sdbzd/et-dps-io/actions/workflows/test.yml)

Rust 编写的离线只读解析库和命令行工具，面向 WPS 表格、演示及相关 Office 格式。按文件内容识别 CFB 和 OOXML。Windows x64 版只需复制一个 `et-dps-io.exe` 即可运行。无需另装 VC++ 运行库、Rust、Python、Office 或 WPS。

[下载 Windows x64 版](https://github.com/sdbzd/et-dps-io/releases/download/v0.2.0/et-dps-io-0.2.0-windows-x64.zip) · [版本说明和校验文件](https://github.com/sdbzd/et-dps-io/releases/tag/v0.2.0) · [读取范围](#读取范围)

## 使用

从 [Releases](https://github.com/sdbzd/et-dps-io/releases) 下载正式版 ZIP，按 [校验说明](RELEASE.md) 核对摘要。解压后可传入多个文件，程序依次向标准输出写入 UTF-8 JSON，每个文件一行。Windows 下建议在命令提示符或 PowerShell 7.4 以上使用重定向。

```console
et-dps-io.exe --version
et-dps-io.exe --help
et-dps-io.exe report.et meeting.dps > result.jsonl
```

若文件名以 `--` 开头，请用 `et-dps-io.exe -- 文件名`。每条记录带文件路径。错误记录包含 error，后续文件继续处理。全成功退出码为 0，任一读取失败返回 1，缺少参数返回 2。当前输出均标记 scope=partial。JSON 包含文件正文，不要把业务文档的结果上传到公开仓库。

从源码构建使用 Rust stable 和 Cargo。库接口为 et_dps_io::read(path) 和 et_dps_io::inspect(bytes)。

```sh
cargo build --release --locked --target x86_64-pc-windows-msvc
cargo test --release --locked --all-targets --target x86_64-pc-windows-msvc
```

## 导出 DPS、DPT 和 PPT 中的图片

```console
et-dps-io.exe --extract-images meeting-images meeting.dps
```

目标目录须为新目录，已存在时程序退出，不会覆盖文件。程序按当前页面和母版的形状引用查找图片，校验图片表中的偏移、长度及标识符。同一图片记录即使被多页引用也只写一次。支持原始 PNG、JPEG、GIF 字节。矢量图片不转换，未匹配的引用列入清单。此命令限二进制演示，默认读取命令不会写出图片。

打开导出目录的 manifest.json 可以查找每张图的用途。images 中的 uses 记录页码或母版序号（从 1 开始）、内部页面 ID、形状 ID 和角色。picture_index 从 0 开始，对应读取结果的 pictures 数组。缺失素材会出现在 unresolved，未导出的格式没有 file 字段。

## 二进制演示表格

在 `slides[].shapes[]` 中查找 `is_table=true`。对完整的矩形网格，`table` 按行列给出文字，`table_shape_ids` 提供对应单元格的图形编号。读取时请避免重复统计子图形文字。合并单元格等复杂布局可能只有原始图形和 `unresolved_table=true`。

## 读取批注

- 工作表按地址查询普通批注，例如 `sheets[0].comments.A1` 中的 `author` 和 `text`。没有值的单元格也能有批注。二进制表格还保留对象编号和显示标记，XLSX 视源文件提供富文本。线程讨论与普通批注的结构不同，目前表格仅覆盖普通批注。
- 演示按页查询 `slides[0].comments`。二进制批注和传统 PPTX 批注保留可用的作者、正文、时间和原始坐标。现代 PPTX 批注的回复在 `replies` 中。尚未完整解析提及、任务和锚点。二进制时间未附时区，不能直接当成 UTC。
- 若作者或正文不完整，请检查 `partial`、`unresolved_author`、`comment_warnings` 和 `comment_error`。没有批注的工作表可省略 `comments`。批注与演讲备注分别读取，分享结果前请检查作者信息。

## 追溯图表和公式

- BIFF8 工作表的 charts[].series_data 保存系列名称、值、分类和气泡大小。单表直接引用提供 sheet 和 range。自动来源、文字常量、跨工作簿引用和复杂表达式分别保留状态。程序不会读取外部工作簿。
- formula_info 记录公式标志和共享锚点。formula_groups 记录共享或数组公式范围。二进制共享公式依据单元格的 shared 标志判断成员。BIFF8 独立数组常量的完整表达式保存在锚点及对应公式组，其他成员使用 `formula_anchor` 引用它并单独保留缓存结果。XLSX 依照共享索引 si 关联锚点，允许共享区域内出现普通公式和另一组共享公式。
- BIFF8 的 `styles` 保留单元格格式和样式格式，`linked_attributes` 列出与父样式关联的属性，`palette` 保存自定义调色板。XLSX 通过单元格的 `style` 查找 `styles`，其中的 fontId、fillId、borderId、xfId 分别关联字体、填充、边框和基础样式。XML 的属性值按原字符串保留，主题色未换算为最终 RGB。`blank_styles` 保存带格式空单元格。
- XLSX 工作表的 charts[].part 和 PPTX 图形的 chart_part 指向顶层 chart_parts。系列保留原始引用公式与可用的缓存点。缓存点包含原有索引，数值使用字符串以保留精度。

## 富文本与跨表引用

- BIFF8 公式的 `formula_info.sheet_references` 记录工作表范围的首表、末表及外部工作簿名。例如 `=SUM(Sheet2:Sheet5!A11)` 涵盖从 Sheet2 到 Sheet5 的连续工作表。外部引用保留文件名，不展开路径或访问文件。已识别的引用无法与公式可靠匹配时，保留原有表达式，用 `unresolved_xti` 列出引用索引。暂未覆盖全部公式指令，也不重算公式。
- 表格单元格的 `rich_string` 对应工作簿 `rich_strings` 下的同名数字键。BIFF8 的 `runs` 记录字体变更，首次变更前沿用单元格字体。XLSX 的内联富文本直接保存在单元格的 `rich_text` 中。内容相同但字体不同的字符串各自保留格式。
- DPS 和 PPT 的形状可通过 `text` 读取正文。独立文本块在 `text_blocks` 中，引用提纲的形状通过 `outline_index` 查找本页 `outline_blocks`。每个块的 `paragraph_runs` 和 `character_runs` 分别保存显式段落和字符格式。字体索引对应顶层 `fonts`。格式记录异常时检查 `style_warning`。
- PPTX 的形状正文、表格单元格和备注分别使用 `rich_text`、`table_rich_text` 和 `notes_rich_text`。可在 `paragraphs[].runs[]` 查找文字、高亮、字段和换行。主题色与显式颜色分别保留，未解析全部继承样式。
- 富文本的 `start` 和 `end` 是从零开始的 UTF-16 代码单元偏移，左闭右开。二进制演示的末尾段落标记记作 `terminal`，不计入正文长度。PPTX 每两个相邻段落之间计一个分隔符。

## 打印设置与超链接

- ET、ETT、XLS 和 XLSX 工作表在 `print_settings` 中保留纸型编号、方向、缩放、按页适配、分页符及页眉页脚。页边距 `margins_inches` 的单位是英寸。页眉页脚保留控制码。二进制文件指示使用打印机默认值时，程序跳过未初始化的打印参数。
- `area_formula` 表示打印区域，`titles_formula` 表示每页重复的行或列。BIFF8 支持本表绝对引用及多个区域的并集，XLSX 保留原始定义。遇到不支持的组合或损坏的设置时，可检查 `partial` 与 `warnings`。这些字段不预测特定打印机的实际分页。
- 工作表的 `hyperlinks` 按原始区域列出链接。`range` 可以是单格或整段区域，`target` 是目标地址，`location` 是文档内位置。XLSX 另在 `drawing_hyperlinks` 下按图形记录图片和按钮的链接。
- DPS 和 PPT 的形状、独立文本块及提纲块在 `hyperlinks` 中保存动作，按 `id` 查询文档顶层的同名目标表。备注中的链接见所属页的 `notes_hyperlinks`。PPTX 形状和富文本片段分别保存链接，正文、表格和备注使用各自所属部件的关系表。
- `trigger` 区分点击和悬停。`slide_id` 是目标幻灯片的持久标识，`slide_number` 是当前顺序中从 1 开始的页码。下一页、上次查看等相对动作保留在 `jump` 中。读取器不打开链接、不运行宏或启动外部程序。分享 JSON 前请检查其中的文件路径、邮件地址和网址。

## 条件格式、透视表与演示结构

- 工作表的 `conditional_formats` 按规则组列出作用区域和条件，`validations` 包含数据验证区域、提示和限制。二进制表格的普通条件支持数值、字符串、布尔值、错误和单元格引用，复杂操作数保留为 `unparsed_tokens`。新版 CF12 规则主要识别类型，标记为 `details_partial`。XLSX 保留公式文本、优先级、色阶阈值和部分颜色信息。
- BIFF8 和 XLSX 的 `pivot_tables` 给出行、列、筛选和值字段。使用 `cache_part` 查找工作簿的 `pivot_caches`，同名透视表可引用不同缓存。记录内的 `shared_index` 对应该列 `fields` 下的 `items`，索引从 0 开始。缓存可能含有历史数据，分享输出前请检查。读取器不刷新数据源。
- BIFF8 只读取当前视图引用的透视缓存。视图的 `cache_id` 指向全局缓存表，`cache_part` 是容器里的实际路径。支持普通内嵌值、共享项、分组映射和隐藏项。每个缓存最多处理 50 万个值和索引。暂不支持的缓存或损坏的缓存会标记 `partial` 并记录原因。
- DPS、PPT 和 PPTX 的 `page_corners` 保存变换后的四个顶点，`page_box` 依次为幻灯片上的左边界、上边界、宽和高。二进制演示使用母版单位，PPTX 使用 EMU。组合成员的 `group_id` 指向父组合。原始锚点仍保留，无法换算的子图形标记 `unresolved_geometry`。
- DPS 和 PPT 的 `master_chain` 记录母版 ID 链，`inherit` 记录继承标志。PPTX 的 `layout_part` 和 `master_part` 可依次定位版式和母版。占位符缺失的坐标依次从版式和母版补齐，保留本页已有坐标和文本。
- `transition` 记录换页信息，`timeline` 记录时间树、部分触发条件和目标形状。二进制演示的 `parent` 为从 0 开始的节点索引，PPTX 的 `parent_id` 为源节点 ID。节点数包含容器和控制节点，不能用作可见动画数量。

## 读取范围

| 文件内容 | 已实现 | 主要缺口 |
|---|---|---|
| BIFF8 表格，含 ET、ETT、XLS 样本 | 表名、顺序、可见性、单元格、公式表达式及缓存、跨表引用、富文本字体、定义名称、日期、合并区域、字体与样式索引、行列信息、冻结窗格、图表系列与数据区域、共享公式关系及部分数值缓存、条件格式与数据验证、部分透视表及缓存、独立数组常量、样式关联、批注、超链接和打印设置 | 公式重算、格式渲染、完整 CF12 规则、计算字段及部分分组、完整图形 |
| 二进制演示，含 DPS、DPT、PPT 样本 | 最新编辑链、页面顺序、尺寸、母版、文本框、字符与段落格式、提纲、备注关联、形状、原始锚点与组合坐标换算、图片引用、裁剪与旋转属性、原始位图导出、母版链、转场、批注、超链接、页面跳转和部分动画信息 | 富文本排版、内联位图、矢量图导出、动画和媒体播放 |
| XLSX | 单元格、公式、日期、可见性、合并区域、定义名称、图表公式与缓存、条件格式、数据验证、透视表字段和缓存记录、样式表、共享公式、共享与内联富文本、冻结窗格、批注、超链接和打印设置 | 样式渲染、图表布局、透视表刷新 |
| PPTX | 关系表页序、形状与组合坐标、正文、表格和备注中的富文本、图片关系、图表系列与缓存、占位符位置继承、批注、超链接、转场与动画节点 | 主题与样式继承、SmartArt、完整视觉还原 |

只读，无编辑和写回功能。源文件上限 64 MiB，ZIP 声明展开总量上限 128 MiB，最多 10,000 项。独立 XML 元数据扫描单项上限 32 MiB，工作表过大时标记 metadata_skipped，其他超限部件可能导致文件读取失败。仅对可信本地文件使用，未做恶意文件隔离。加密文件、未知容器和同时声明两种主文档的包会被拒绝。文件扩展名不作为格式证明。

## 兼容性回归

推送和拉取请求默认仅在 Windows x64 编译并测试。手动运行可选择其他平台。Windows 打包会核对已链接的系统 DLL，将 EXE 单独复制到新的中文目录中，整批读取所有样本并确认输入文件摘要没有变化。Python 是比对工具。外部测试文件按提交和 SHA-256 锁定，仅在测试时下载，仓库及构建产物不包含这些文件。

| 样本组 | 文件数 | 代表性内容 |
|---|---:|---|
| ET | 6 | 2 个空白工作簿、2 个带嵌入图表的工作簿、2 个图表预设文件 |
| ETT | 12 | 16 张表、1,752 个非空单元格、231 处合并区域 |
| DPS | 10 | 9 个初始化模板，另有 1 份 33 页中文演示 |
| DPT | 3 | 4 张幻灯片、5 个母版 |
| XLS / PPT | 53 | Apache POI 和 LibreOffice 公开测试文档，含二进制透视表、数组常量、共享公式、跨表与外部引用、混排字体、批注、超链接、页眉页脚、分页符、中文、非连续页序和多种图片 |
| XLSX / PPTX | 17 | 15 份 Apache POI 样本含共享公式、透视表、条件格式、高亮、批注、区域链接、页眉页脚、表格字体和母版，2 份本地生成样本含中文、隐藏表、公式、表格与备注 |

101 份样本用于检查指定字段，其中 99 份为锁定摘要的外部文档，另有 2 份在测试时生成。另有生成文件覆盖图表、色阶、数据验证、动画、自动换页、重排后的跳转、打印标题和图形链接。二进制样本回归覆盖 47 处图表引用、453 个共享公式单元格，以及一份 33 页 DPS 中 122 张位图的逐字节导出检查。该演示中另检查 153 个文本块（49 个非空）的段落和字符范围、64 个组合子图形、1,265 个时间节点与 662 条行为记录的形状关联。不同语言版本可能共享内容，样本量不代表独立功能数量。对比依据是 xlrd、openpyxl、python-pptx 以及项目的 Python 二进制解析器。两套实现可能存在相同遗漏。单元格值与公式缓存通过比对，不保证所有公式表达式等价。形状数量与公式数量是解析统计，不能作为视觉或计算准确率。目标为逐项通过约定测试集，仍需 WPS 真机对照。

```powershell
python -m pip install -r requirements.txt
python fetch_cases.py
$env:POI_DIR = "poi-cases"
$env:NATIVE_EXE = "target/x86_64-pc-windows-msvc/release/et-dps-io.exe"
python -m unittest -v
python compare.py $env:NATIVE_EXE
```

建议 Python 3.12。未设置变量时，unittest 跳过对应的外部文件或原生程序检查。

## Windows WPS 校验

仅用 Windows PowerShell 与 WPS 桌面程序即可核对合成样本。请按 [实机核对说明](tools/wps/使用说明.txt) 另存并重开 ET 与 DPS，再运行 Verify.ps1。CI 中的 `-SourceOnly` 仅核对 XLSX 与 PPTX 源文件。

也可安装支持 COM 的 WPS、requirements.txt 中的依赖和 pywin32 后，指定已构建的原生程序运行校验。

```powershell
python wps_check.py --exe .\target\x86_64-pc-windows-msvc\release\et-dps-io.exe
```

传入 --exe 或配置 NATIVE_EXE 时，报告分别列出 Python 和 Rust 的结果，两者均通过才判定通过。两项都未设置时只运行 Python，报告中的 rust_tested 为 false。脚本只打开新建测试副本，尝试查找本机类型库中的原生格式枚举，再另存为 ET、DPS 并检查内容。若本机未公开对应枚举，可传入经该版本确认的 --et-id、--dps-id。需独立确认保存格式。结果保存在新建的 wps-* 目录。此项不包含在云端 CI 通过数内。

样本清单见 [WPS 文件来源](wps-cases.tsv)、[Apache POI 样本摘要](poi.sha256) 和 [LibreOffice 样本摘要](lo.sha256)。解析逻辑参照 [MS-XLS](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-xls/) 与 [MS-PPT](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-ppt/)。
