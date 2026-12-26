# et-dps-io · 0.1.0 开发验证版

独立的 WPS 表格和演示读取项目。目标是按版本、样本和功能逐项达到 100% 兼容。当前用 Python 构建只读验证基线，后续可供 Rust 实现做差异回归。原 wpsio 仓库保持独立。

## 快速运行

Python 3.12，在项目根目录执行

```
python -m pip install -r requirements.txt
python -m et_dps_io book.et deck.dps > result.jsonl
python -m unittest -v test_read.Local
```

每个文件输出一行 UTF-8 JSON，任一失败返回 1，其余继续。库接口为 `from et_dps_io import read`，传入路径。仅用于受信任的本地样本。输入上限 64 MiB，ZIP 声明展开上限 128 MiB。未完成恶意输入隔离。只读取内容，不调用宏、公式计算或外部办公软件。

## 覆盖边界

|内容|已实现|仍待实现或验证|
|---|---|---|
|ET / DPS|按内部结构路由，未知结构明确失败|WPS 原生保存样本目前各 0 份，私有记录、版本差异和模板待验证|
|BIFF 工作簿|表名、顺序、可见性、非空格值、日期、错误、格式编号和合并区域|公式仅缓存值，缺少公式树、完整样式、图表、透视表和打印布局|
|PPT 二进制|当前编辑链、页面顺序、提纲文字与绘图文本框分开提取|两路文字非视觉阅读顺序，缺少母版、备注、动画、媒体和完整排版|
|XLSX / PPTX|表格公式文本、基础格式、演示形状及位置、组合、表格、图片类型和备注|公式重算、主题继承、渲染和写回|

所有成功结果均标记 partial。扩展名只记录来源，不证明由 WPS 生成。不支持加密文件。BIFF 日期按工作簿纪元转换。PPTX 坐标为 EMU，组合内使用本地坐标。

## 回归

本轮 Linux Python 3.12 通过 7 项本地测试与 7 项外部样本测试。外部输入来自 [Apache POI](https://github.com/apache/poi/tree/trunk/test-data)，未随源码再分发。测试只验证断言覆盖的内容。联网复测时运行

```
python fetch_cases.py
POI_DIR=poi-cases python -m unittest -v
```

PowerShell 下先执行 `$env:POI_DIR="poi-cases"` 再运行测试。下载脚本按 SHA-256 核对输入。默认 CI 仅运行本地用例。

## WPS 真机验收

Windows 桌面装有 WPS 表格、演示及可用的 COM 接口时运行

```
python -m pip install pywin32
python wps_check.py
```

脚本在新建的 wps-* 目录生成两份测试文件，尝试从已安装类型库查找原生格式枚举，分别另存、关闭副本、读取并生成 report.json。未在 Windows 执行。若类型库没有对应枚举，只能使用当前版本确认的原生格式编号传入 --et-id 和 --dps-id。需核实保存格式，避免把改名的 Office 文件纳入原生样本。脚本不会退出共享 WPS 进程。

首轮门槛为两种格式各自通过中文、顺序和基础内容检查。公式表达式或缓存值任一匹配仅算基础检查。后续按 WPS 版本建立独立样本集，补充公式、日期、隐藏表、图表、母版、图片、动画、备注和大文件。读取成功率、字段一致率、逐页渲染差异分别统计。空样本不计通过，未覆盖项不得标记兼容。原生读写往返和可编辑性另行验收。
