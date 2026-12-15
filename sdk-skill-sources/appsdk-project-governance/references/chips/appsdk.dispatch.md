# appsdk.dispatch · 命令分发

从命令行参数选出已绑定的操作，或显示帮助。用 `appsdk version` 验证调用，用 `appsdk verify --help` 验证帮助分支。入口在 `rust/src/skeleton/mod.rs`，命令表在 `rust/src/config/mod.rs`。

## resolve

`argv → bound` · `Pure`

输入为原始参数列表。首次访问时按 Ontology 绑定整张命令表，后续复用绑定结果。任一行的关系无效，整表拒绝加载，帮助分支也不会绕开校验。共享的 `catalog::bind_command` 只取首个参数，按命令或别名查一次已绑定的表，保留尾部参数。本步输出 `ResolvedCommand`，不调用业务函数。

无命令或直接请求帮助时返回帮助文本。仅剩一个帮助参数时，除非该行声明自行处理帮助，否则返回该命令的用法，未命中时返回全局用法。普通调用传出已绑定的操作与剩余参数，未知命令报用法错误。排查时先核对 `appsdk dagpipe inspect` 的 `commands`，若连检查命令都不可用，直接查表中对象、关系和别名冲突。

## invoke

`bound → result` · `External`

只接收 `ResolvedCommand`。收到帮助文本就输出并结束。收到已绑定操作时，按规范命令名开始记录调用，原样交给该操作处理剩余参数。正常返回后结束记录。直接传入未解析参数会在编译期失败。实际文件写入或外部调用由被选中的操作承担。

在没有项目配置的临时目录运行 `appsdk verify --help`，应只显示用法。改用 `appsdk verify .` 后才进入 [verify](verify.md) 的配置读取步骤。
