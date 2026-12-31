# Studio 界面与交互

创建、修改或评审界面与交互时，按当前工作区的 `$ui-ux-design` 指引执行。先在现有 Studio 里走一遍相关操作，确认用户怎样选择、预览、纠正、应用和退出。沿用现有的布局、字号、控件、焦点与快捷键约定。

## 找到实际运行的代码

- [index.html](index.html) 是页面入口。[Windows 宿主](../src/desktop.rs)在编译时把脚本和样式依次拼成 `/app.js` 与 `/app.css`。脚本共享全局作用域。新增文件时核对注册、加载顺序、同名符号和样式覆盖。修改后重新构建桌面程序再看效果。
- [studio.js](studio.js) 管工程状态与请求，[timeline.js](timeline.js) 管定位和刷新，[commands.js](commands.js) 管命令。画布选取看 [pick.js](pick.js)，正视编辑看 [artboard.js](artboard.js)，画面复核看 [inspection.js](inspection.js)。核对末尾加载的 [surface.js](surface.js) 和 [surface.css](surface.css) 是否影响当前路径。

## 保持草稿、画面和提交一致

- 沿用 `rpc`、`edit`、`change` 和已有的 `serial`、`accept` 处理。异步回包要对上当前工程、修订、选区和预览请求。快速切帧或换工程时丢弃过期结果。编辑权限、坐标和实际影响范围以[宿主](../src/AGENTS.md)为准。
- 用户应能看出当前对象、时段和待确认项。换目标、取消和应用各有明确结果。输入中文时留意组合输入、文本框焦点和全局快捷键。外来文字用 `textContent` 或现有 `esc` 显示。

## 实机检查

按[测试说明](../tests/README.md)准备 `$app` 和独立工作目录。桌面脚本需要 Node.js 和 `playwright-core`。选择相符场景，如对象操作用 `./tests/studio_ui.ps1 -App $app -Case objects -Sample headlines`。确认实际执行的是新构建。

布局变化可对照 `940x620` 与 `1536x940`，检查遮挡、滚动、键盘操作和退出。测原生客户区时在运行脚本前设置 `$env:FRAMEWEFT_UI_VIEWPORT = '940x620'` 和 `$env:FRAMEWEFT_UI_NATIVE = '1'`，同时保持 `FRAMEWEFT_UI_DPR` 未设置。记录实际尺寸和 DPI，区分模拟视口与实机结果。
