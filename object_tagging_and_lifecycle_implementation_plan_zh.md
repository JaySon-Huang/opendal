# OpenDAL 对象标签（Tagging）与桶生命周期（Lifecycle）实施计划

- 状态：讨论稿（未实施）
- 日期：2026-08-28
- 基线 commit：`12048da0d`
- 关联 RFC 草稿：`core/core/src/docs/rfcs/0000_object_tagging_and_lifecycle.md`（及 `_zh.md`）

## 0. 交付节奏：两个阶段，各自闭环

每个阶段按「**实现 → 测试验证 → 提交 commit**」完整闭环，阶段一验证通过并 commit 后才开始阶段二。任一阶段验证失败，在本阶段内修复后重新验证，不带病进入下一阶段。

| 阶段 | 范围 | 验证方式 | 产出 commit |
|---|---|---|---|
| 阶段一 | Tagging：写时打标 + `get/set/delete_tagging` 对象标签操作 | 格式/lint/单测 + MinIO 行为测试（含 presign × tagging 实测） | `feat: support object tagging` |
| 阶段二 | Lifecycle：最小核心模型 + `set/get/delete_lifecycle` 桶级操作 | 格式/lint/单测 + MinIO 行为测试 | `feat: support bucket lifecycle management` |

提交约定（按 AGENTS.md）：

- commit message 用英文、conventional 风格（参考近期提交如 `feat(services/s3): support object restoration (#8143)`）；不添加 AI 署名或 co-author trailer。
- 每个 commit 只包含本阶段相关文件（`git status` / `git diff --staged` 逐一核对）。
- RFC 草稿修订随阶段一 commit 一并提交（见第 5 节）。

## 1. 背景与探索结论

为 OpenDAL 增加两类管理平面能力：**对象标签**与**桶生命周期**（整配置 set/get/delete）。经代码探索核实：

1. **架构现状**：`raw::Access` 已在 Operator 运行时重构（#7779）中改名为 `raw::Service`（每个方法携带 `OperationContext`，定义于 `core/core/src/raw/accessor.rs:109-263`）；`Accessor`/`AccessorImpl`、`LayeredAccess`/`impl_layered_access!` 均已移除。操作经 `Servicer = Arc<dyn ServiceDyn>` 分发，`ServiceDyn`（accessor.rs:266-349）的所有方法均为必需，配 blanket impl 与 `Arc<T>` 反向桥接。
2. **Layer 转发是主要成本**：layer 全部手工实现 `Service`（5 个核心 layer + 20 个外部 layer crate）。给 trait 新增带默认 `Unsupported` 实现的方法时，**每一层都必须显式补转发**，否则调用会在最外层命中默认实现、永远到不了真实后端。
3. **现成模板**：`restore`（#8143，commit `43002e13f`，50 个文件）完整演示了新增操作类型的全部触点：trait 方法（默认 Unsupported）→ `ServiceDyn` + blanket impls → `Operation` 枚举（`raw/operation.rs`）→ `ops.rs`/`rps.rs` → `capability.rs` → Operator 公开 API（`operator.rs` + `operator_futures.rs` + `options.rs`）→ `blocking/operator.rs` 包装 → 全部 layer 转发 → 行为测试。
4. **Tagging 写入路径**完全镜像 `user_metadata` 管线：`types/options.rs`（WriteOptions）→ `operator_futures.rs` → `raw/ops.rs`（OpWrite）→ capability → 服务请求构造。s3 注入点：`core/services/s3/src/core.rs` 的 `insert_metadata_headers`（约 443 行）与 `CreateMultipartUpload`（约 988-993 行）。
5. **S3 标签读取限制**：HeadObject/GetObject 只返回 `x-amz-tagging-count`（计数，不含键值），标签键值只能走 `GetObjectTagging` 专用 API → **不修改 `Metadata`**，读取统一走 `get_tagging` 操作。
6. **行为测试可本地复现**：CI 对 s3 使用 MinIO（`fixtures/s3/docker-compose-minio.yml`），MinIO 支持对象标签与桶生命周期（ILM）API。
7. 仓库内目前无任何 tagging/lifecycle 相关代码（`oss/cos/obs/tos/b2` 为 s3 的复制分叉，各自独立实现）。

## 2. 已确认的设计决策

| 决策点 | 结论 |
|---|---|
| Tagging 读取侧 | 做完整对象标签操作：`get_tagging` / `set_tagging` / `delete_tagging` 三个新 Service 方法 + 写时打标 |
| Lifecycle 模型宽度 | 最小核心：prefix 过滤 + expiration + transition（暂不含 Tag/Size 过滤、NoncurrentVersion*、AbortMultipart） |
| 服务后端范围 | 第一批：s3 + oss + cos |
| 交付方式 | 两个阶段各自闭环：实现 → 测试验证 → 提交 commit |

---

## 3. 阶段一：Tagging

### 3.1 范围与公开 API

```rust
// 写时打标（FutureWrite / FutureWriter builder，镜像 user_metadata）
op.write_with("path").tagging([("env", "prod")]).await?;

// 对象标签操作（3 个新 Service 方法，默认返回 Unsupported）
op.get_tagging("path").await?;                       // -> HashMap<String, String>
op.set_tagging("path", [("k", "v")]).await?;         // 整体替换标签集
op.delete_tagging("path").await?;
```

- `blocking::Operator` 提供对应 `spawn_block` 包装（镜像 restore）。
- 无 Options 结构体（当前无条件参数；后续需要时再补，不破坏兼容）。
- `Metadata` 不改：键值无法从 HEAD 获得，读取统一走 `get_tagging`。

### 3.2 实现步骤

按依赖顺序推进，core 管线先行、服务随后、测试收尾：

1. `core/core/src/types/capability.rs`：新增 `write_with_tagging: bool`、`tagging: bool`（对象标签读写操作）。
2. `core/core/src/raw/ops.rs`：`OpWrite.tags: Option<HashMap<String, String>>` + builder/getter + `From<WriteOptions>`；新增 `OpGetTagging`、`OpSetTagging { tags }`、`OpDeleteTagging`。
3. `core/core/src/raw/rps.rs`：`RpGetTagging { tags }`、`RpSetTagging`、`RpDeleteTagging`。
4. `core/core/src/raw/operation.rs`：`GetTagging` / `SetTagging` / `DeleteTagging` 变体 + `into_static` 映射。
5. `core/core/src/raw/accessor.rs`：`Service` 三个新方法（默认 `ErrorKind::Unsupported`，照抄 restore 形状）；`ServiceDyn` 三个必需 `*_dyn` + blanket impl + `Arc<T>` bridge。
6. `core/core/src/types/options.rs`：`WriteOptions.tags`。
7. `core/core/src/types/operator/operator_futures.rs`：`FutureWrite` / `FutureWriter` 增加 `.tagging()` builder；`operator.rs` 增加三个公开方法 + `*_inner`（capability 早返回 Unsupported）。
8. `core/core/src/blocking/operator.rs`：三个包装。
9. `core/core/src/layers/correctness_check.rs`：capability 门控。
10. **25 个 layer 手工补转发**：核心 5 个（`capability_override` / `complete` / `correctness_check` / `error_context` / `simulate`）+ `core/layers/` 下 20 个 crate（restore commit 的文件清单即逐文件 checklist）。
11. facade（`core/src/lib.rs`）：确认新公开类型的再导出。
12. 服务实现（s3 + oss + cos）：
    - **s3**（`core/services/s3/src/core.rs`）：PUT / 分片上传注入 `x-amz-tagging: k1=v1&k2=v2`（键值 URL 编码）；`Get/Put/DeleteObjectTagging`（`/{key}?tagging` 子资源 + quick-xml serde `Tagging/TagSet/Tag`）；`NoSuchTagSet` 错误码归一为空 map（兼容实现可能返回 404）。
    - **oss**：`x-oss-tagging` header + `?tagging` 子资源；`oss_initiate_upload`（约 660 行）目前无 meta 注入点，需补 tagging 注入。
    - **cos**：`x-cos-tagging` header（含 multipart initiate，约 462 行）+ `?tagging` 子资源。
    - 各服务 `docs.md` 增补说明；各服务 `backend.rs` capability 置 true。
13. 测试代码：
    - `core/tests/behavior/async_write.rs`：`test_write_with_tagging`（capability 门控，镜像 `test_write_with_user_metadata`）。
    - 新 `core/tests/behavior/async_tagging.rs`：write→get 往返、set→get→delete→get；`main.rs` 注册。
    - 各服务 `core.rs` 内 XML serde 单元测试（仓库惯例，如 s3 core.rs:1128）。
    - `.github/services/{s3,oss,cos}/*/action.yml` 按后端支持度加 capability overrides（镜像 restore commit 对 action.yml 的改法）。

### 3.3 测试验证（通过标准）

```bash
cd core
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo nextest run --workspace --all-features

# MinIO 真实服务行为测试（s3）
docker compose -f fixtures/s3/docker-compose-minio.yml up -d --wait
OPENDAL_TEST=s3 cargo test behavior --features tests,services-s3
```

通过标准：

1. 上述 fmt / clippy / nextest 全绿；仓库级 `./scripts/workspace.py cargo fmt -- --check` 通过。
2. MinIO 行为测试全绿，覆盖：write→get_tagging 往返一致；set_tagging→get_tagging→delete_tagging→get_tagging（最终为空）；capability 未开启的服务上操作返回 `Unsupported`。
3. **presign × tagging 实测**：在 MinIO 上验证 presigned write URL 携带 tags 时 `x-amz-*` header 被正确签名；异常则在文档中限制该组合。
4. XML serde 单元测试覆盖 s3/oss/cos 三家的请求构造与响应解析。

### 3.4 提交 commit

- 提交内容：本阶段全部 core/services/tests/CI 改动 + RFC 草稿修订（见第 5 节）。
- 建议 commit message：`feat: support object tagging`（正文简述：write-time tagging via `x-amz-tagging` 家族 header、`get/set/delete_tagging` 操作、s3/oss/cos 实现、MinIO 行为测试）。
- 提交前核对 `git status` 无本阶段之外的文件混入。

---

## 4. 阶段二：Lifecycle（最小核心）

### 4.1 范围与公开 API

```rust
op.set_lifecycle(cfg).await?;
op.get_lifecycle().await?;      // 未配置 → ErrorKind::NotFound
op.delete_lifecycle().await?;
```

新公开类型 `core/core/src/types/lifecycle.rs`（house 风格 builder）：

```rust
pub struct LifecycleConfig { rules: Vec<LifecycleRule> }
pub struct LifecycleRule { id: String, enabled: bool, prefix: Option<String>,
                           expiration: Option<Expiration>, transition: Option<Transition> }
pub struct Expiration { days: Option<u64>, date: Option<Timestamp> }
pub struct Transition { days: u64, storage_class: String }   // vendor 字符串，文档说明
```

最小核心：无 Tag/Size 过滤、无 NoncurrentVersion* / AbortMultipart（后续演进）。

### 4.2 实现步骤

与阶段一同构（此时管线扩展套路已在阶段一验证过）：

1. `capability.rs`：`lifecycle: bool`。
2. `raw/ops.rs` / `raw/rps.rs`：`Op/Rp{Set,Get,Delete}Lifecycle`；`raw/operation.rs` 三个变体。
3. `raw/accessor.rs`：`Service` 3 方法 default Unsupported + `ServiceDyn` / blanket impl。
4. `types/lifecycle.rs` 公开类型；`operator.rs` / `operator_futures.rs` 公开 API；`blocking/operator.rs` 包装；`correctness_check.rs` 门控。
5. 25 个 layer 手工补转发（复用阶段一 checklist）。
6. 服务实现（s3 + oss + cos）：
   - **s3**：`Put/Get/DeleteBucketLifecycle`（`/?lifecycle`）+ quick-xml serde；GET 解析同时接受 `Filter{Prefix}` 与 legacy 顶层 `Prefix`；`NoSuchLifecycleConfiguration` → `NotFound`。
   - **oss**（顶层 Prefix XML 风格）、**cos**（Filter 风格）：各 fork 内实现。
   - 各服务 `docs.md`、capability 更新。
7. 测试代码：新 `core/tests/behavior/async_lifecycle.rs`（`main.rs` 注册）+ 各服务 XML serde 单元测试 + CI action overrides（不支持 lifecycle 的后端关闭，如 seaweedfs / r2 / ceph 视实测）。

### 4.3 测试验证（通过标准）

```bash
cd core
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo nextest run --workspace --all-features
docker compose -f fixtures/s3/docker-compose-minio.yml up -d --wait
OPENDAL_TEST=s3 cargo test behavior --features tests,services-s3
```

通过标准：

1. fmt / clippy / nextest 全绿；仓库级格式检查通过。
2. MinIO 行为测试全绿，覆盖：set_lifecycle→get_lifecycle **语义断言**（MinIO 会规范化配置，不做字节等值，断言规则 id/prefix/expiration 存在）；未配置桶 get_lifecycle→`NotFound`；delete_lifecycle→get_lifecycle→`NotFound`；不支持服务返回 `Unsupported`。
3. 阶段一的 tagging 行为测试回归不破坏。

### 4.4 提交 commit

- 提交内容：本阶段全部改动（若实现中发现与 RFC 设计有偏差，同步修订 RFC 草稿并说明）。
- 建议 commit message：`feat: support bucket lifecycle management`（正文简述：`LifecycleConfig/LifecycleRule` 最小核心模型、`set/get/delete_lifecycle` 操作、s3/oss/cos 实现、MinIO 行为测试）。
- 提交前核对 `git status` 无本阶段之外的文件混入。

## 5. RFC 草稿修订要点（随阶段一 commit 提交）

两份草稿（en/zh）按最终设计同步修订：

- `Service` / `OperationContext` 架构命名（原稿基于已移除的 `Access` / `Accessor` 抽象）。
- 标签操作改为 `get/set/delete_tagging` 三个 Service 方法；删除「stat 从 Metadata 读回标签键值」的设计（S3 HEAD 只有计数）。
- Lifecycle 收敛为最小核心模型（prefix + expiration + transition）。
- 服务范围明确为 s3 + oss + cos。
- 不注册到 `rfcs/mod.rs`（编号在 RFC PR 时处理）。

## 6. 风险与注意事项

1. **6 个新 trait 方法 × 25 个 layer 手工转发**：面广但纯机械，以 restore commit 为逐文件 checklist；阶段二可完全复用阶段一的套路。
2. **oss/cos 依赖 CI 真实服务验证**：本地无真实凭证，实现依据官方 API 文档；行为测试由 CI 真实服务运行覆盖，若有偏差再修。
3. **AGENTS.md「AI-Assisted Contributions」政策**：提交 Issue/PR 前需人工实质性复核；PR 中需披露 AI 的实质性角色与假设；s3 相关验证已在 MinIO 真实服务复现，oss/cos 待 CI 真实服务验证。
4. **presign × tagging 签名行为**：`x-amz-*` header 必须被签名，需在 MinIO 实测确认（阶段一验证标准第 3 条）。
5. **oss/cos/obs/tos/b2 为复制分叉**：本批只做 s3/oss/cos，其余服务后续机械跟进。
