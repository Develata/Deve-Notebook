# 在 Mac 上写笔记

桌面版在一个窗口里显示主分支的文件树和标签页。打开文档后直接打字，窗口底部显示路径、分支、光标位置和保存进度。其他人修改同一篇文档时，窗口会跟着更新。

把同一版本的 `deve` 和 `deve-desktop` 放在同一目录。用本机已初始化、在默认状态目录中登记过的仓库。只给出仓库目录就能浏览文件树。也可用 `tree list` 找到 64 位十六进制文档 ID，启动时直接打开文档。

```sh
./deve-desktop --store <目录>
./deve tree list --store <目录>
./deve-desktop --store <目录> --doc <文档ID>
```

将尖括号和其中的文字一起替换成实际值。桌面会连接已有的本机 host，必要时用旁边的 `deve` 启动一个。通过符号链接启动时，以实际程序所在的目录为准。它不从 PATH 找程序。点窗口关闭按钮或按 ⌘Q 会关闭所有文档并退出。⌘W 关闭当前标签，也能取消正在打开的文档。编辑器尚未打开时，即使磁盘拒绝写入也能取消，原有副本仍在磁盘上。

桌面沿用系统账户主目录下的 `~/.deve` 和其中的设备密钥。`~/.deve/desktop/client` 存放锁、客户端记录和本地恢复副本，排除在系统备份之外。其他版本留下的副本可能包含正文，请保留这个目录。若启动时显示 `Deve is running`，先关闭占用它的实例。参数错误退出码为 2，找不到仓库或不能使用私有目录时为 1。

## 文件树和标签页

按 ⌃⌘S 显示或隐藏侧栏。窗口窄于 900 点时，侧栏会遮住正文，选中文档后自动收起。点文件夹可展开或折叠，点文档在当前标签打开，按住 ⌘ 点文档则新开标签。已经打开的文档会切到前台。遇到同名项，从第二项起会显示 ID 的前八位。名称里的控制字符和文字方向标记显示为转义序列。

- 用 Tab 或 ⇧Tab 在控件间移动，Esc 回到正文。在树里按 ↑ ↓ 选择，← 收起或回到上级，→ 展开或进入第一项。⌘↓ 打开，⌘↵ 在新标签打开。
- 点树顶端的加号新建文档，点方框加号新建文件夹。位置是所选文件夹内或所选文档旁。按 ↵ 重命名所选项。输入名称后按 ↵ 或点别处提交，Esc 取消。名称须占 1 到 255 个 UTF-8 字节，不能含斜杠或空字符，也不能是 `.` 或 `..`。
- 拖到文件夹可移动，停留 0.6 秒会展开，拖到列表下方空白处移到根目录。Esc 取消。⌘⌫ 直接移入废纸篓，可在状态栏放回最近一项。若原位置不可用，关闭拒绝提示，再选另一个文件夹或仓库根目录。
- 等待确认时行首有省略号。超过 10 秒或断线时可以选择“不再等待”，已发出的请求仍可能生效。拒绝和不确定的结果会保留到你看过并关闭提示，重启后仍能看到。
- ⌃Tab 和 ⌃⇧Tab 切换标签。点当前标签的 ×、中键点标签或按 ⌘W 关闭。标签排不下时可在标签栏滚动。最近使用的三篇文档可保持连接，其余标签重新打开时会按字符找回阅读位置和选区，撤销步骤会丢失。如果后台文档都有待确认的修改或保留的文字，可以取消等待。

新建文档按回车后，如果已经继续操作，文档会留在树中，点状态栏的“打开”即可。放回提示保留十秒，开始下一项文件操作或点关闭图标也会结束。删除后要重新选择才能再删除。移动满 4 点才开始拖动。

窗口跟随系统的浅色、深色和增强对比度设置。切换外观保留滚动位置和选区。

## 常用命令

| 操作 | Mac | 命令 ID |
|---|---|---|
| 新建文档 / 文件夹 | ⌘N / 菜单 | `doc.create` / `dir.create` |
| 打开 / 在新标签打开 | ⌘↓ / ⌘↵ | `node.open` / `tab.open` |
| 重命名 / 删除 | ↵ / ⌘⌫ | `node.rename` / `node.delete` |
| 关闭 / 上一页 / 下一页 | ⌘W / ⌃⇧Tab / ⌃Tab | `tab.close` / `tab.prev` / `tab.next` |
| 侧栏 / 实时与源码切换 | ⌃⌘S / ⌘/ | `view.toggle-sidebar` / `view.toggle-source` |
| 实时 / 源码 / 分屏 / 预览 | 视图菜单 | `view.mode.live` / `view.mode.source` / `view.mode.split` / `view.mode.preview` |
| 剪切 / 复制 / 粘贴 / 全选 | ⌘X / ⌘C / ⌘V / ⌘A | `cut` / `copy` / `paste` / `select-all` |
| 撤销 / 重做 / 退出 | ⌘Z / ⇧⌘Z / ⌘Q | `undo` / `redo` / `app.quit` |
| 打开文档 / 查找命令 | ⌘K / ⇧⌘P | `palette.open` / `palette.commands` |

按 ⌘K，最近打开的文档排在前面。输入名称或文件夹里的几个词，顺序不限。最多显示 50 项。输入 `>` 后可按标题或 ID 查找命令。↑ ↓ 选择，↵ 执行，⌘↵ 在新标签打开文档。灰色命令选中后会说明原因。命令作用于原先选中的内容。Esc 或点外面返回。

## 写作和阅读

系统管理的字体沿用文件映射，其他字体整份读入内存，同一文件的多个字面共用一份数据，累计超过 32 MiB 时跳过新文件，若没有其他字体可用，该字符会显示为缺字框。

从 **View** 菜单切换模式。选区和撤销记录会保留。

- **Live** 是默认模式。光标附近显示 Markdown 源码，其他地方直接显示排版。公式会稍后刷新，在公式后按退格键会先进入源码。
- **Source** 显示完整源码。按 ⌘/ 在 Live 和 Source 之间切换。
- **Preview** 只供阅读、选择和复制。
- **Split** 左边写源码，右边看预览。预览跟随左边滚动。点右边可以选择和复制，左边仍标出原来的光标位置。要继续写，点回左边。

单击定位，按住 Shift 单击扩选，双击选词，三击选行。按住拖出上下边缘可滚动。用方向键移动，配合 Shift 扩选，⌥←/→ 按词移动，⌘←/→ 到显示行首尾，⌘↑/↓ 到文档首尾，Page Up 和 Page Down 翻屏。回车换行，支持的列表项会续写，空项退出列表。按退格或向前删除键删除选区或相邻字符。

⌘A 全选，⌘C 复制，⌘X 剪切，⌘V 粘贴纯文本。直接输入或粘贴时，无法配对的 UTF-16 码元会显示为 �。复制的是 Markdown 源码，包含选中的格式标记。没有选区时剪贴板保持原样。剪切要等系统接收文本后才删除，期间正文或选区发生变化就保留原文。⌘Z 撤销，⇧⌘Z 重做。撤销和重做要等本机服务确认后才显示，光标随确认结果移动时会滚动到可见位置。

## 链接

按住 ⌘ 指向链接可在状态栏查看地址。在同一链接上按下和松开，期间不拖动，即可打开。普通点按仍然定位光标。网页和邮件交给系统，仓库内的相对路径按当前文件树逐级精确匹配，同名取第一项。⇧⌘ 点按可新开标签。路径不能越过根目录。标题链接用 `#标题`，重复标题依次加 `-1`、`-2`。找不到标题时保留阅读位置。

## 用输入法写字

在可写的正文里开始组字。光标处会出现单行输入框，下划线表示正在组的字。若已选中文字，输入框会出现在选区开头，原文仍可见。确认后才替换选区，取消会保留原文。别人改动上文时，输入框跟随选区。框内换行显示为空格，提交到正文时保留原文的换行。

点框内不会移动光标。点框外、从菜单执行命令、切换模式或退出，都会先提交正在组的字。单击框外时，光标移到刚才点中的字符处。这一次不会启动拖选或选词。切到其他应用时，由输入法决定是否结束组字。

暂停期间不能开始组字。已经开始的可以继续或取消。如果提交时不能写入，状态栏上方会出现 **Not in the document**，显示总数和最早一段的开头。**Edit** 菜单里的三个命令都针对最早一段。

- **Insert Refused Text** 在当前光标处放回，若有选区就替换选区。等文档恢复可写后再试。
- **Copy Refused Text** 复制完整内容，仍保留这一段。磁盘写入失败时也能用。
- **Discard Refused Text** 放弃这一段。

这些文字也随本地副本保存。关闭后它们会成为之前会话的副本，当前还没有浏览这些副本或放回旧草稿的界面。重要文字请在退出前复制出来。

组字暂时显示在独立框内。正文不向输入法提供周围文字，不能直接用长按重音菜单替换正文。单行框支持范围替换。由窗口结束组字后，下一次按键前的迟到输入会被忽略，这也可能挡住用鼠标选择的候选字或表情。真实拼音和重音菜单仍待实机验证。加粗、斜体快捷键尚未实现。

## 保存和退出

关闭和退出会先结束组字，再停止接收修改。如果服务正常，所有打开的文档合起来最多等一秒确认最后的输入。连接暂停时直接写本地恢复副本。写完副本才退出，磁盘写入可能超过一秒。下次打开会核对已确认的内容，未确认的文字可能只在本地副本中。若关闭已打开的文档时保存失败，窗口保留且只读，仍会接收其他人的修改。可先选中、复制，再检查磁盘空间和权限，重新关闭。

恢复副本只保存文字，不能重放撤销和重做。若关闭时仍有未确认的撤销或重做，窗口会保留并提示。即使会话已结束，仍会同时提示未确认的操作。可以等待确认，也可以再次关闭，之后请核对文档和历史记录。

## 窗口底部的提示

界面随系统偏好选择简体中文或英文。下表列出英文提示。连接中断、会话终止或只读原因会优先于文档过长和旧副本无法读取的提示。

| 提示 | 含义和处理 |
|---|---|
| Connecting to Deve… | 正在连接本机 host。 |
| Deve is busy. Waiting for a connection… | 连接已满，会等待空位。 |
| The deve program is missing. Put it beside deve-desktop. | 检查同目录下的可执行文件。 |
| Checking previous changes… | 正在向 host 核对先前的修改。 |
| Reading or saving local backups… | 正在读取或写入本地恢复副本。 |
| Loading the document… | 已连接，正在等文档正文。 |
| Saved | 本机服务已确认全部修改，也没有未完成的组字或待处理文字。 |
| Composing… | 正在组字，尚未写入正文。 |
| Not saved. Use Edit to insert, copy or discard the first text. | 打开 Edit 菜单处理最早的一段拒收文字。 |
| Recording refused. Open the input method test document. | 仅测试版使用，请打开指定的测试文档。 |
| Saving… | 还有修改待确认，包括删除和撤销。 |
| Not saved. Local draft (代码). | 文字已离开正文，仍在本地草稿中，尚不能确认写盘结果。若显示 MovedToTrash 或 TargetTrashed，文档已移入废纸篓，窗口停止接收修改，请恢复文档后重开。 |
| Undo or redo not confirmed (代码). | 撤销或重做未得到确认，请核对正文。若显示 MovedToTrash 或 TargetTrashed，请恢复文档后重开。 |
| Not saved. A copy is kept on this device. | 之前留下的副本在本机，正文中可能没有这段文字。 |
| Not saved. Copy your changes or close to keep a local backup. | 修改无法正常提交。请先复制，再关闭以保存本地副本。 |
| Preview is read only. | 当前焦点在预览中，请切回编辑区。 |
| Text too large. Nothing inserted. Paste the text in smaller parts. | 单次输入过大，整次未插入。请分段粘贴。 |
| Too much pending text. Wait for saving, then try again. | 有太多待确认的文字，请等保存完成后重试。 |
| Command refused. Nothing changed. | 本次操作未执行，请核对当前正文和选区后重试。 |
| Read only. No author is assigned to this device (AuthorNotBound). | 仓库没有为此设备指定作者。 |
| Read only (代码). | host 只允许读取，括号内是原因。 |
| Connection paused (代码). Retrying… | 连接暂停，将自动重试，最长间隔十秒。 |
| Check the disk. Retrying the local backup… | 检查空间和目录权限，客户端会重试。 |
| Some previous backups could not be read. | 先前的部分副本无法读取，请保留原文件。 |
| This document is too long to display. | 文档仍打开，但超过了渲染长度限制。 |
| The repository is damaged (StoreCorrupt). Check it with deve check. | 仓库损坏，已停止尝试。用 `deve check` 检查。 |
| Another repository answered. Check the store. | 仓库或目录不符，请核对后重开。 |
| Another version of Deve is running. Stop it or wait for it to exit. | 版本不兼容，等旧 host 退出后重开。 |
| Could not read local backups. Check the disk. | 无法读副本，检查磁盘后重开。 |
| Could not open this document. / This document is closed. / Cannot continue (代码). | 本次打开或阅读已结束。核对文档 ID、仓库和提示中的代码。 |
| Undo or redo unconfirmed. Close again to leave without confirmation. | 撤销或重做尚未确认。再次关闭可能放弃这次操作。 |
| Closing… | 正在完成本地保存和关闭。 |
| Could not save the backup. Check the disk and close again. | 保存失败，窗口会保留。检查磁盘后再次关闭。 |
| Text may be stale / Updates stopped … Backup failed. | 副本保存失败，正文可能已经过时或已停止更新。先复制需要的文字，检查磁盘后再次关闭。 |
