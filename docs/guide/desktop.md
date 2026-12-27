# 在 Mac 上阅读一篇笔记

6b-1 是只读版。一个窗口显示主分支的一篇文档，支持滚动和调整窗口大小。其他客户端的修改会自动出现。断线时可以继续阅读已显示的内容。这个版本没有输入、选区、剪贴板或切换文档的功能。

把同一版本的 `deve` 和 `deve-desktop` 放在同一目录。用本机已初始化、在默认状态目录中登记过的仓库。先从目录列表找到文档的 64 位十六进制 ID，再打开它。

```sh
./deve tree list --store <目录>
./deve-desktop --store <目录> --doc <文档ID>
```

将尖括号和其中的文字一起替换成实际值。桌面会连接已有的本机 host，必要时用旁边的 `deve` 启动一个。它不从 PATH 找程序。点关闭、按 ⌘W 或 ⌘Q 都会结束这次阅读，也可以用来取消正在打开的文档。

桌面沿用系统账户主目录下的 `~/.deve` 和其中的设备密钥。`~/.deve/desktop/client` 存放锁、客户端记录和本地恢复副本，排除在系统备份之外。其他版本留下的副本可能包含正文，请保留这个目录。若启动时显示 `Deve is running`，先关闭占用它的实例。参数错误退出码为 2，找不到仓库或不能使用私有目录时为 1。

## 窗口底部的提示

| 提示 | 含义和处理 |
|---|---|
| Connecting to Deve… | 正在连接本机 host。 |
| Deve is busy. Waiting for a connection… | 连接已满，会等待空位。 |
| The deve program is missing. Put it beside deve-desktop. | 检查同目录下的可执行文件。 |
| Checking previous changes… | 正在向 host 核对先前的修改。 |
| Reading or saving local backups… | 正在读取或写入本地恢复副本。 |
| Loading the document… | 已连接，正在等文档正文。 |
| Read only | 当前版本只供阅读。 |
| Read only. No author is assigned to this device (AuthorNotBound). | 仓库也没有为此设备指定作者。 |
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
| Closing… | 正在完成本地保存和关闭。 |
| Could not save the backup. Check the disk and close again. | 保存失败，窗口会保留。检查磁盘后再次关闭。 |
