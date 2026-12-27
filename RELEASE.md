# ET & DPS IO 0.2.0

Windows x64 离线只读工具。解压后只需 `et-dps-io.exe` 即可使用，无需管理员权限，也无需另装 Rust、Python、VC++ 运行库、Office 或 WPS。

可提取 ET、ETT、XLS、XLSX 中的单元格、公式与缓存、工作表属性、批注等内容，以及 DPS、DPT、PPT、PPTX 中的页面、文字、备注、形状和批注。程序按文件内容识别格式，逐文件输出 UTF-8 JSON。完整字段范围见随包的 README.md。

## 使用

在解压目录中打开命令提示符，替换示例中的文件名。

```bat
et-dps-io.exe --version
et-dps-io.exe "报价表.et" "会议演示.dps" > result.jsonl
et-dps-io.exe --extract-images "会议图片" "会议演示.dps"
```

图片导出支持二进制演示中的 PNG、JPEG、GIF，目标目录必须尚不存在。批量读取时，单个文件失败会输出错误记录，后续文件继续处理。全部成功时退出码为 0，有读写错误时为 1，参数错误时为 2。

## 校验下载

将 ZIP 和同名的 .sha256 文件下载到同一目录，在 PowerShell 中运行以下命令。

```powershell
$zip = 'et-dps-io-0.2.0-windows-x64.zip'
$expected = (Get-Content "$zip.sha256" -Raw).Split(' ')[0]
if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $expected) { throw 'ZIP 校验失败' }
```

解压后，SHA256SUMS.txt 列出包内文件摘要，BUILD.json 记录构建提交、工具链和程序摘要，THIRD-PARTY.txt 包含第三方许可。程序未签名。仅从可信渠道获取并处理可信文档。

## 兼容范围

Windows 自动化回归覆盖 99 份固定摘要的外部样本和 2 份生成文档。检查指定字段、独立 EXE 运行、输入未被改写和错误隔离。该测试不含 WPS 桌面另存与重开验证。

单个输入上限为 64 MiB。输出标记 `scope=partial`。复杂公式、主题继承、部分批注和媒体可能缺失。仅提取已有缓存值，不重算公式。不提供编辑、写回、版面渲染、动画播放、宏执行或加密文档读取。输出可能包含个人信息，请妥善保存。
