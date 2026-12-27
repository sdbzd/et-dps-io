# ET & DPS IO

[![reader-tests](https://github.com/sdbzd/et-dps-io/actions/workflows/test.yml/badge.svg)](https://github.com/sdbzd/et-dps-io/actions/workflows/test.yml)

Rust 编写的离线只读解析库和命令行工具，面向 WPS 表格、演示及相关 Office 格式。按文件内容识别 CFB 和 OOXML。运行原生程序无需安装 Python、Office 或 WPS。当前为 0.2.0-alpha.3。

## 使用

在 [Actions](https://github.com/sdbzd/et-dps-io/actions/workflows/test.yml) 中选择最近一次成功的构建，下载对应系统的产物。解压后可传入多个文件，程序依次向标准输出写入 UTF-8 JSON，每个文件一行。Windows 下建议在命令提示符或 PowerShell 7.4 以上使用重定向。

```console
et-dps-io.exe report.et meeting.dps > result.jsonl
```

每条记录带文件路径。错误记录包含 error，后续文件继续处理。全成功退出码为 0，任一读取失败返回 1，缺少参数返回 2。当前输出均标记 scope=partial。JSON 包含文件正文，不要把业务文档的结果上传到公开仓库。

从源码构建使用 Rust stable 和 Cargo。库接口为 et_dps_io::read(path) 和 et_dps_io::inspect(bytes)。

```sh
cargo build --release --locked
cargo test --locked
```

## 导出 DPS、DPT 和 PPT 中的图片

```console
et-dps-io.exe --extract-images meeting-images meeting.dps
```

目标目录须为新目录，已存在时程序退出，不会覆盖文件。程序按当前页面和母版的形状引用查找图片，校验图片表中的偏移、长度及标识符。同一图片记录即使被多页引用也只写一次。支持原始 PNG、JPEG、GIF 字节。矢量图片不转换，未匹配的引用列入清单。此命令限二进制演示，默认读取命令不会写出图片。

打开导出目录的 manifest.json 可以查找每张图的用途。images 中的 uses 记录页码或母版序号（从 1 开始）、内部页面 ID、形状 ID 和角色。picture_index 从 0 开始，对应读取结果的 pictures 数组。缺失素材会出现在 unresolved，未导出的格式没有 file 字段。

## 追溯图表和公式

- BIFF8 工作表的 charts[].series_data 保存系列名称、值、分类和气泡大小。单表直接引用提供 sheet 和 range。自动来源、文字常量、跨工作簿引用和复杂表达式分别保留状态。程序不会读取外部工作簿。
- formula_info 记录公式标志和共享锚点。formula_groups 记录共享或数组公式范围。共享区域内可有例外，按单元格的 shared 标志判断成员。
- XLSX 工作表的 charts[].part 和 PPTX 图形的 chart_part 指向顶层 chart_parts。系列保留原始引用公式与可用的缓存点。缓存点包含原有索引，数值使用字符串以保留精度。

## 条件格式、透视表与演示结构

- 工作表的 `conditional_formats` 按规则组列出作用区域和条件，`validations` 包含数据验证区域、提示和限制。二进制表格的普通条件支持数值、字符串、布尔值、错误和单元格引用，复杂操作数保留为 `unparsed_tokens`。新版 CF12 规则主要识别类型，标记为 `details_partial`。XLSX 保留公式文本、优先级、色阶阈值和部分颜色信息。
- XLSX 的 `pivot_tables` 给出行、列、筛选和值字段。使用 `cache_part` 查找工作簿的 `pivot_caches`，同名透视表可引用不同缓存。记录内的 `shared_index` 对应该列 `fields` 下的 `items`，索引从 0 开始。缓存可能含有历史数据，分享输出前请检查。读取器不刷新数据源。
- DPS 和 PPT 的 `master_chain` 记录母版 ID 链，`inherit` 记录继承标志。PPTX 的 `layout_part` 和 `master_part` 可依次定位版式和母版。占位符缺失的坐标依次从版式和母版补齐，保留本页已有坐标和文本。
- `transition` 记录换页信息，`timeline` 记录时间树、部分触发条件和目标形状。二进制演示的 `parent` 为从 0 开始的节点索引，PPTX 的 `parent_id` 为源节点 ID。节点数包含容器和控制节点，不能用作可见动画数量。

## 读取范围

| 文件内容 | 已实现 | 主要缺口 |
|---|---|---|
| BIFF8 表格，含 ET、ETT、XLS 样本 | 表名、顺序、可见性、单元格、公式表达式及缓存、定义名称、日期、合并区域、字体与样式索引、行列信息、冻结窗格、图表系列与数据区域、共享公式关系及部分数值缓存、条件格式与数据验证 | 公式重算、格式继承与渲染、完整 CF12 规则、二进制透视表、完整图形 |
| 二进制演示，含 DPS、DPT、PPT 样本 | 最新编辑链、页面顺序、尺寸、母版、文本框、提纲、备注关联、形状和原始锚点、图片引用、裁剪与旋转属性、原始位图导出、母版链、转场和部分动画信息 | 富文本排版、内联位图、矢量图导出、组合坐标转换、动画和媒体播放 |
| XLSX | 单元格、公式、日期、可见性、合并区域、定义名称、图表公式与缓存、条件格式、数据验证、透视表字段和缓存记录 | 样式、图表布局、透视表刷新 |
| PPTX | 关系表页序、形状与组合、文本、表格、备注、图片关系、图表系列与缓存、占位符位置继承、转场与动画节点 | 主题与样式继承、SmartArt、完整视觉还原 |

只读，无编辑和写回功能。源文件上限 64 MiB，ZIP 声明展开总量上限 128 MiB，最多 10,000 项。独立 XML 元数据扫描单项上限 32 MiB，工作表过大时标记 metadata_skipped，其他超限部件可能导致文件读取失败。仅对可信本地文件使用，未做恶意文件隔离。加密文件、未知容器和同时声明两种主文档的包会被拒绝。文件扩展名不作为格式证明。

## 兼容性回归

每次推送、拉取请求及手动运行均在 Windows 和 Linux 编译并测试。Python 是比对工具。外部测试文件按提交和 SHA-256 锁定，仅在测试时下载，仓库及构建产物不包含这些文件。

| 样本组 | 文件数 | 代表性内容 |
|---|---:|---|
| ET | 6 | 2 个空白工作簿、2 个带嵌入图表的工作簿、2 个图表预设文件 |
| ETT | 12 | 16 张表、1,752 个非空单元格、231 处合并区域 |
| DPS | 10 | 9 个初始化模板，另有 1 份 33 页中文演示 |
| DPT | 3 | 4 张幻灯片、5 个母版 |
| XLS / PPT | 20 | Apache POI 公开测试文档，含公式、条件格式、日期、中文、非连续页序和多种图片 |
| XLSX / PPTX | 5 | 3 份 Apache POI 样本含透视表、条件格式和母版，2 份本地生成样本含中文、隐藏表、公式、表格与备注 |

56 份样本用于检查指定字段。另有生成文件覆盖图表、色阶、数据验证、动画和自动换页。二进制样本回归覆盖 47 处图表引用、365 个共享公式单元格，以及一份 33 页 DPS 中 122 张位图的逐字节导出检查。该演示中另检查 1,265 个时间节点与 662 条行为记录的形状关联。不同语言版本可能共享内容，样本量不代表独立功能数量。对比依据是 xlrd、openpyxl、python-pptx 以及项目的 Python 二进制解析器。两套实现可能存在相同遗漏。单元格值与公式缓存通过比对，不保证所有公式表达式等价。形状数量与公式数量是解析统计，不能作为视觉或计算准确率。目标为逐项通过约定测试集，仍需 WPS 真机对照。

```sh
python -m pip install -r requirements.txt
python fetch_cases.py
export POI_DIR=poi-cases
export NATIVE_EXE=target/release/et-dps-io
python -m unittest -v
python compare.py "$NATIVE_EXE"
```

PowerShell 使用 $env:POI_DIR 和 $env:NATIVE_EXE 设置对应变量。建议 Python 3.12。未设置变量时，unittest 跳过对应的外部文件或原生程序检查。

## Windows WPS 校验

安装支持 COM 的 WPS、requirements.txt 中的依赖和 pywin32 后，指定已构建的原生程序运行校验。

```powershell
python wps_check.py --exe .\target\release\et-dps-io.exe
```

传入 --exe 或配置 NATIVE_EXE 时，报告分别列出 Python 和 Rust 的结果，两者均通过才判定通过。两项都未设置时只运行 Python，报告中的 rust_tested 为 false。脚本只打开新建测试副本，尝试查找本机类型库中的原生格式枚举，再另存为 ET、DPS 并检查内容。若本机未公开对应枚举，可传入经该版本确认的 --et-id、--dps-id。需独立确认保存格式。结果保存在新建的 wps-* 目录。此项不包含在云端 CI 通过数内。

样本清单见 [WPS 文件来源](wps-cases.tsv) 和 [Office 文件摘要](poi.sha256)。解析逻辑参照 [MS-XLS](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-xls/) 与 [MS-PPT](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-ppt/)。
