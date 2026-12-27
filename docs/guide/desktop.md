# 在 Mac 上写笔记

6b-2 在一个窗口里打开主分支的一篇文档。打开后直接打字，窗口底部会显示保存进度。其他人修改同一篇文档时，窗口会跟着更新。

把同一版本的 `deve` 和 `deve-desktop` 放在同一目录。用本机已初始化、在默认状态目录中登记过的仓库。先从目录列表找到文档的 64 位十六进制 ID，再打开它。

```sh
./deve tree list --store <目录>
./deve-desktop --store <目录> --doc <文档ID>
```

将尖括号和其中的文字一起替换成实际值。桌面会连接已有的本机 host，必要时用旁边的 `deve` 启动一个。通过符号链接启动时，以实际程序所在的目录为准。它不从 PATH 找程序。点关闭、按 ⌘W 或 ⌘Q 都会关闭文档并退出，也可以用来取消正在打开的文档。编辑器尚未打开时，即使磁盘拒绝写入也能取消，原有副本仍在磁盘上。

桌面沿用系统账户主目录下的 `~/.deve` 和其中的设备密钥。`~/.deve/desktop/client` 存放锁、客户端记录和本地恢复副本，排除在系统备份之外。其他版本留下的副本可能包含正文，请保留这个目录。若启动时显示 `Deve is running`，先关闭占用它的实例。参数错误退出码为 2，找不到仓库或不能使用私有目录时为 1。

## 写作和阅读

系统管理的字体沿用文件映射，其他字体整份读入内存，同一文件的多个字面共用一份数据，累计超过 32 MiB 时跳过新文件，若没有其他字体可用，该字符会显示为缺字框。

从 **View** 菜单切换模式。选区和撤销记录会保留。

- **Live** 是默认模式。光标附近显示 Markdown 源码，其他地方直接显示排版。公式会稍后刷新，在公式后按退格键会先进入源码。
- **Source** 显示完整源码。按 ⌘/ 在 Live 和 Source 之间切换。
- **Preview** 只供阅读、选择和复制。
- **Split** 左边写源码，右边看预览。预览跟随左边滚动。点右边可以选择和复制，左边仍标出原来的光标位置。要继续写，点回左边。

单击定位，按住 Shift 单击扩选，双击选词，三击选行。按住拖出上下边缘可滚动。用方向键移动，配合 Shift 扩选，⌥←/→ 按词移动，⌘←/→ 到显示行首尾，⌘↑/↓ 到文档首尾，Page Up 和 Page Down 翻屏。回车换行，支持的列表项会续写，空项退出列表。按退格或向前删除键删除选区或相邻字符。

⌘A 全选，⌘C 复制，⌘X 剪切，⌘V 粘贴纯文本。直接输入或粘贴时，无法配对的 UTF-16 码元会显示为 �。复制的是 Markdown 源码，包含选中的格式标记。没有选区时剪贴板保持原样。剪切要等系统接收文本后才删除，期间正文或选区发生变化就保留原文。⌘Z 撤销，⇧⌘Z 重做。撤销和重做要等本机服务确认后才显示，光标随确认结果移动时会滚动到可见位置。

## 保存和退出

关闭和退出都会先停止接收修改。如果服务正常，最多等一秒确认最后的输入。连接暂停时直接写本地恢复副本。写完副本才退出，磁盘写入可能超过一秒。下次打开会核对已确认的内容，未确认的文字可能只在本地副本中。若关闭已打开的文档时保存失败，窗口保留且只读，仍会接收其他人的修改。可先选中、复制，再检查磁盘空间和权限，重新关闭。

恢复副本只保存文字，不能重放撤销和重做。若关闭时仍有未确认的撤销或重做，窗口会保留并提示。即使会话已结束，仍会同时提示未确认的操作。可以等待确认，也可以再次关闭，之后请核对文档和历史记录。

当前版本没有副本列表、放回草稿或放弃副本功能。看到 **Not saved** 时请保留恢复目录。现在只接收输入法直接提交的文字，组字过程不显示，指定替换范围的提交会被拒绝。中文组字、Tab、加粗和斜体命令、切换文档都还没有实现。

## 窗口底部的提示

连接中断、会话终止或只读原因会优先于文档过长和旧副本无法读取的提示。

| 提示 | 含义和处理 |
|---|---|
| Connecting to Deve… | 正在连接本机 host。 |
| Deve is busy. Waiting for a connection… | 连接已满，会等待空位。 |
| The deve program is missing. Put it beside deve-desktop. | 检查同目录下的可执行文件。 |
| Checking previous changes… | 正在向 host 核对先前的修改。 |
| Reading or saving local backups… | 正在读取或写入本地恢复副本。 |
| Loading the document… | 已连接，正在等文档正文。 |
| Saved | 本机服务已确认全部修改。 |
| Saving… | 还有修改待确认，包括删除和撤销。 |
| Not saved. Local draft (代码). | 文字已离开正文，仍在本地草稿中，尚不能确认写盘结果。若显示 MovedToTrash 或 TargetTrashed，文档已移入废纸篓，窗口停止接收修改，请恢复文档后重开。 |
| Undo or redo not confirmed (代码). | 撤销或重做未得到确认，请核对正文。若显示 MovedToTrash 或 TargetTrashed，请恢复文档后重开。 |
| Not saved. A copy is kept on this device. | 之前留下的副本在本机，正文中可能没有这段文字。 |
| Not saved. Copy your changes or close to keep a local backup. | 修改无法正常提交。请先复制，再关闭以保存本地副本。 |
| Preview is read only. | 当前焦点在预览中，请切回编辑区。 |
| Text too large. Nothing inserted. | 单次输入过大，整次未插入。请分段粘贴。 |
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
