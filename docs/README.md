# Fraqon 文档

本目录存放所有需要长期维护的项目文档。代码内注释留在代码里，不放这里。

## 索引

| 文档 | 内容 | 状态 |
|---|---|---|
| [PLAN.md](PLAN.md) | 产品定位、技术选型、架构、里程碑、风险 | v0.4，现行 |
| [FEATURES.md](FEATURES.md) | 功能全集矩阵：来源、阶段、人日估算、取舍建议 | 现行 |
| [BENCH.md](BENCH.md) | 性能与体积的实测数值（唯一来源） | 现行 |
| [REFERENCES.md](REFERENCES.md) | 对标产品与参考实现的仓库地址、技术栈、可读文件 | 现行 |
| [ARCHITECTURE.md](ARCHITECTURE.md) | 分层结构与模块边界（M1 起补全） | 待写 |
| [adr/0001-rust-skia-cross-platform.md](adr/0001-rust-skia-cross-platform.md) | 为什么是 Rust + Skia 自绘而不是 Swift / Tauri / Slint | 已接受 |


## 约定

- 文件名用全大写加下划线：`PLAN.md`、`ARCHITECTURE.md`、`NAMING.md`、`BENCH.md`。
- 架构决策走 `adr/NNNN-短标题.md`，编号连续不复用；已废弃的决策不删除，在文首标 `已废弃` 并指向新决策。
- 文档里的路径一律相对**仓库根目录**书写，不写本机绝对路径。
- 一个事实只在一处维护：数值型结论（延迟、内存、包体积）以 `BENCH.md` 为准，其它文档只引用不复制。
