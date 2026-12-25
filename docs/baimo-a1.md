# A1 文件管理器适配器 v1

仅限隔离进程启用 BAIMO_FILES_A1=1。管理器提供私有 /control 和只读 /work。不要在日常桌面打开此开关。Unix socket /control/files.sock 每连接一条 UTF-8 JSON，含换行最多 8192 字节，响应一行。权限来自外层私有目录和挂载，视图标识只用于定位，无法替代访问控制。

```json
{"version":1,"action":"observe"}
{"version":1,"action":"activate","view":"<从 observe 复制>"}
{"version":1,"action":"select","view":"<从 observe 复制>","names":["tests"]}
```

observe 返回 app、version 和 views。每项包含 view、directory、active、ready、items 和 selected。空目录名表示根。等 ready 后再操作。仅枚举 /work 下标签，每个最多 128 项。进程或标签变化后应重新获取句柄。activate 复用 TabActivate，select 复用 select_paths，只接受当前列表中的直接子项，最多 32 项，空列表清除选区。成功后客户端再次 observe 核对实际状态。

错误包括 invalid_request、stale_view 和 invalid_action_or_item。连接超时可能发生在操作已执行之后，应先回读。此版本只支持查询、切换标签和选区。文件变更和交付由外部管理器负责。没有开放任意路径、执行、删除、撤销或通用跨应用发现。
